//! WP10 telemetry contract 9: project analytics read model, derived linked task trace, labelled usage report,
//! redacted export, bounded retention/deletion records and configurable
//! per-project retention policy records over the existing event ledger and
//! boundary telemetry (Round 9 Q156, Round 10 Q190). Pure value types and fail-closed
//! validation only: no storage, network, clock, randomness or authority.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::TELEMETRY_CONTRACT_VERSION;
use crate::event::EventType;
use crate::quota::TelemetryLabel;
use crate::task::TaskStatus;

/// Upper bound for a bounded trace or export listing limit.
pub const MAX_TELEMETRY_TRACE_LIMIT: u32 = 256;
/// Upper bound for one bounded identity, session, tool or effort correlation
/// token.
pub const MAX_TELEMETRY_CORRELATION_CHARS: usize = 128;
/// Upper bound for one delegation slot token; matches the storage delegation
/// slot validation (`validate_slot`).
pub const MAX_TELEMETRY_DELEGATION_SLOT_CHARS: usize = 128;
/// Upper bound for one `source_ref` token: `subagent:<slot>:finished` over the
/// maximum delegation slot length.
pub const MAX_TELEMETRY_SOURCE_REF_CHARS: usize =
    "subagent:".len() + MAX_TELEMETRY_DELEGATION_SLOT_CHARS + ":finished".len();
/// Upper bound for the number of distinct cost buckets in one usage report.
pub const MAX_TELEMETRY_COST_BUCKETS: usize = 1024;
/// Upper bound for the number of task events one bounded retention/deletion
/// call may remove.
pub const MAX_TELEMETRY_PRUNE_ROWS: u32 = 256;
/// Upper bound for the number of non-event telemetry rows one bounded
/// retention/deletion call may remove across all ten tables.
pub const MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS: u32 = 256;
/// Upper bound for the number of CLI canary values registered for one export.
pub const MAX_TELEMETRY_CANARIES: usize = 16;
/// Upper bound for the characters of one CLI canary value.
pub const MAX_TELEMETRY_CANARY_CHARS: usize = 256;
/// Upper bound for a per-project telemetry retention `max_event_age_seconds`
/// policy bound (10 years).
pub const MAX_TELEMETRY_RETENTION_AGE_SECONDS: u64 = 315_360_000;

/// Fixed label order used by every per-label row of the usage report.
pub const TELEMETRY_LABEL_ORDER: [TelemetryLabel; 5] = [
    TelemetryLabel::Measured,
    TelemetryLabel::ProviderReported,
    TelemetryLabel::Calculated,
    TelemetryLabel::Estimated,
    TelemetryLabel::Unknown,
];

/// Fixed cache observation label order.
pub const TELEMETRY_CACHE_LABELS: [TelemetryLabel; 2] =
    [TelemetryLabel::ProviderReported, TelemetryLabel::Estimated];

/// Fixed waiting reason order (`waiting` wait reasons, then status-derived
/// reasons `retry`, `paused` and `blocked`).
pub const TELEMETRY_WAITING_REASONS: [&str; 10] = [
    "input",
    "approval",
    "credential",
    "quota",
    "budget",
    "dependency",
    "resource",
    "retry",
    "paused",
    "blocked",
];

/// Fixed step outcome kinds read from the loop-detection table.
pub const TELEMETRY_STEP_KINDS: [&str; 8] = [
    "failure",
    "tool_call",
    "rewrite",
    "read",
    "delegation",
    "narration",
    "compression",
    "spend",
];

/// Fixed missing-evidence flag order of the usage report.
pub const TELEMETRY_MISSING_EVIDENCE_FLAGS: [&str; 6] = [
    "attempt_without_close",
    "attempt_without_step_outcome",
    "effect_without_result",
    "handover_attempt_without_record",
    "handover_record_without_attempt",
    "task_without_terminal_outcome",
];

/// True when `value` is a bounded telemetry token: 1..=`max_chars` ASCII
/// characters of `[A-Za-z0-9_.:-]`.
pub fn valid_telemetry_token(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

fn valid_currency(currency: &str) -> bool {
    currency.len() == 3 && currency.bytes().all(|b| b.is_ascii_uppercase())
}

fn valid_pricing_version(version: &str) -> bool {
    !version.is_empty()
        && version.chars().count() <= crate::quota::MAX_TELEMETRY_PRICING_VERSION_CHARS
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

pub(crate) fn label_rank(label: TelemetryLabel) -> usize {
    TELEMETRY_LABEL_ORDER
        .iter()
        .position(|candidate| *candidate == label)
        .unwrap_or(TELEMETRY_LABEL_ORDER.len() - 1)
}

/// A numeric value that always carries its label. `label = unknown` exactly
/// when `value = None`; every other label requires a value and `unknown` is
/// never rendered as zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LabelledCount {
    pub label: TelemetryLabel,
    pub value: Option<u64>,
}

impl LabelledCount {
    pub fn measured(value: u64) -> Self {
        Self {
            label: TelemetryLabel::Measured,
            value: Some(value),
        }
    }

    pub fn calculated(value: u64) -> Self {
        Self {
            label: TelemetryLabel::Calculated,
            value: Some(value),
        }
    }

    pub fn unknown() -> Self {
        Self {
            label: TelemetryLabel::Unknown,
            value: None,
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        match (self.label, self.value) {
            (TelemetryLabel::Unknown, None) => Ok(()),
            (TelemetryLabel::Unknown, Some(_)) | (_, None) => Err("telemetry_report"),
            (_, Some(_)) => Ok(()),
        }
    }

    fn validate_label(&self, allowed: &[TelemetryLabel]) -> Result<(), &'static str> {
        self.validate()?;
        if !allowed.contains(&self.label) {
            return Err("telemetry_report");
        }
        Ok(())
    }
}

/// A bounded text value (for example an effort or outcome label) that always
/// carries its label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LabelledText {
    pub label: TelemetryLabel,
    pub value: Option<String>,
}

impl LabelledText {
    pub fn measured(value: impl Into<String>) -> Self {
        Self {
            label: TelemetryLabel::Measured,
            value: Some(value.into()),
        }
    }

    pub fn unknown() -> Self {
        Self {
            label: TelemetryLabel::Unknown,
            value: None,
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        match (self.label, &self.value) {
            (TelemetryLabel::Unknown, None) => Ok(()),
            (TelemetryLabel::Unknown, Some(_)) | (_, None) => Err("telemetry_report"),
            (_, Some(value)) if !valid_telemetry_token(value, MAX_TELEMETRY_CORRELATION_CHARS) => {
                Err("telemetry_report")
            }
            (_, Some(_)) => Ok(()),
        }
    }
}

/// Fixed trace phase vocabulary derived from the recorded task status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TracePhase {
    Queue,
    Planning,
    Execution,
    Verification,
    Waiting,
    Recovery,
    Stopped,
    Terminal,
}

impl TracePhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queue => "queue",
            Self::Planning => "planning",
            Self::Execution => "execution",
            Self::Verification => "verification",
            Self::Waiting => "waiting",
            Self::Recovery => "recovery",
            Self::Stopped => "stopped",
            Self::Terminal => "terminal",
        }
    }
}

impl fmt::Display for TracePhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Maps a recorded task status to its trace phase.
pub fn trace_phase_for_status(status: TaskStatus) -> TracePhase {
    match status {
        TaskStatus::Draft | TaskStatus::Queued => TracePhase::Queue,
        TaskStatus::Planning => TracePhase::Planning,
        TaskStatus::Running => TracePhase::Execution,
        TaskStatus::Verifying => TracePhase::Verification,
        TaskStatus::Waiting
        | TaskStatus::WaitingForApproval
        | TaskStatus::WaitingForQuota
        | TaskStatus::Paused
        | TaskStatus::Blocked
        | TaskStatus::Retrying => TracePhase::Waiting,
        TaskStatus::Reconciling => TracePhase::Recovery,
        TaskStatus::Stopped => TracePhase::Stopped,
        TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled => TracePhase::Terminal,
    }
}

/// True when `status` is a waiting status whose interval accrues waiting time.
pub fn is_waiting_status(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Waiting
            | TaskStatus::WaitingForApproval
            | TaskStatus::WaitingForQuota
            | TaskStatus::Paused
            | TaskStatus::Blocked
            | TaskStatus::Retrying
    )
}

/// Fixed trace source vocabulary; the declaration order is the tie-break rank
/// for entries with equal recorded timestamps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceSource {
    Event,
    Attempt,
    Delegation,
    CacheObservation,
    StepOutcome,
}

impl TraceSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Event => "event",
            Self::Attempt => "attempt",
            Self::Delegation => "delegation",
            Self::CacheObservation => "cache_observation",
            Self::StepOutcome => "step_outcome",
        }
    }

    pub fn rank(self) -> usize {
        match self {
            Self::Event => 0,
            Self::Attempt => 1,
            Self::Delegation => 2,
            Self::CacheObservation => 3,
            Self::StepOutcome => 4,
        }
    }
}

impl fmt::Display for TraceSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Correlation ids of one trace entry. Request and workflow stay `null` in
/// version 1 because the retained ledger stores no task-scoped request or
/// workflow id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TraceCorrelation {
    pub project_id: String,
    pub task_id: String,
    pub attempt: Option<u32>,
    pub session: Option<String>,
    pub phase: TracePhase,
    pub request: Option<String>,
    pub tool: Option<String>,
    pub subagent: Option<String>,
    pub workflow: Option<String>,
}

/// Parses a canonical positive decimal token: ASCII digits only, no leading
/// zero, at most 20 digits.
fn parse_positive_u64(text: &str) -> Option<u64> {
    if text.is_empty()
        || text.len() > 20
        || text.starts_with('0')
        || !text.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let value = text.parse::<u64>().ok()?;
    (value > 0).then_some(value)
}

fn parse_positive_u32(text: &str) -> Option<u32> {
    u32::try_from(parse_positive_u64(text)?).ok()
}

/// `event:<seq>`; returns the positive event seq.
fn event_source_ref(source_ref: &str) -> Option<u64> {
    source_ref
        .strip_prefix("event:")
        .and_then(parse_positive_u64)
}

/// `cache:<observation_seq>`; returns the positive observation seq.
fn cache_source_ref(source_ref: &str) -> Option<u64> {
    source_ref
        .strip_prefix("cache:")
        .and_then(parse_positive_u64)
}

/// `attempt:<n>:opened` or `attempt:<n>:closed`; returns the attempt number
/// and whether the reference is a close.
fn attempt_source_ref(source_ref: &str) -> Option<(u32, bool)> {
    let rest = source_ref.strip_prefix("attempt:")?;
    let (number, phase) = rest.split_once(':')?;
    let attempt = parse_positive_u32(number)?;
    match phase {
        "opened" => Some((attempt, false)),
        "closed" => Some((attempt, true)),
        _ => None,
    }
}

/// `subagent:<slot>:started` or `subagent:<slot>:finished`; returns the slot
/// and whether the reference is a finish.
fn delegation_source_ref(source_ref: &str) -> Option<(&str, bool)> {
    let rest = source_ref.strip_prefix("subagent:")?;
    let (slot, phase) = rest.rsplit_once(':')?;
    if !valid_telemetry_token(slot, MAX_TELEMETRY_DELEGATION_SLOT_CHARS) {
        return None;
    }
    match phase {
        "started" => Some((slot, false)),
        "finished" => Some((slot, true)),
        _ => None,
    }
}

/// `step:<attempt>:<seq>`; returns the attempt number and positive step seq.
fn step_source_ref(source_ref: &str) -> Option<(u32, u64)> {
    let rest = source_ref.strip_prefix("step:")?;
    let (attempt, seq) = rest.split_once(':')?;
    Some((parse_positive_u32(attempt)?, parse_positive_u64(seq)?))
}

impl TraceCorrelation {
    fn validate(&self) -> Result<(), &'static str> {
        if !valid_telemetry_token(&self.project_id, MAX_TELEMETRY_CORRELATION_CHARS)
            || !valid_telemetry_token(&self.task_id, MAX_TELEMETRY_CORRELATION_CHARS)
        {
            return Err("telemetry_trace");
        }
        if self.attempt == Some(0) {
            return Err("telemetry_trace");
        }
        if self.request.is_some() || self.workflow.is_some() {
            return Err("telemetry_trace");
        }
        for token in [&self.session, &self.tool].into_iter().flatten() {
            if !valid_telemetry_token(token, MAX_TELEMETRY_CORRELATION_CHARS) {
                return Err("telemetry_trace");
            }
        }
        if let Some(subagent) = &self.subagent
            && !valid_telemetry_token(subagent, MAX_TELEMETRY_DELEGATION_SLOT_CHARS)
        {
            return Err("telemetry_trace");
        }
        Ok(())
    }
}

/// One linked trace entry. Carries metadata and bounded correlation ids only;
/// no event payload body, prompt, raw output or reasoning content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskTraceEntry {
    pub ordinal: u64,
    pub source: TraceSource,
    pub source_ref: String,
    pub kind: String,
    pub label: TelemetryLabel,
    pub recorded_at: i64,
    pub state_version: Option<u32>,
    pub correlation: TraceCorrelation,
}

impl TaskTraceEntry {
    fn validate(&self) -> Result<(), &'static str> {
        if self.ordinal == 0
            || self.recorded_at < 0
            || !valid_telemetry_token(&self.source_ref, MAX_TELEMETRY_SOURCE_REF_CHARS)
        {
            return Err("telemetry_trace");
        }
        self.correlation.validate()?;
        if self.correlation.subagent.is_some() != (self.source == TraceSource::Delegation) {
            return Err("telemetry_trace");
        }
        let carries_tool = self.source == TraceSource::StepOutcome && self.kind == "tool_call";
        if self.correlation.tool.is_some() != carries_tool {
            return Err("telemetry_trace");
        }
        match self.source {
            TraceSource::Event => {
                if event_source_ref(&self.source_ref).is_none()
                    || self.label != TelemetryLabel::Measured
                    || self.state_version.is_none()
                    || EventType::from_str(&self.kind).is_err()
                {
                    return Err("telemetry_trace");
                }
            }
            TraceSource::Attempt => {
                let Some((attempt, closed)) = attempt_source_ref(&self.source_ref) else {
                    return Err("telemetry_trace");
                };
                let expected_kind = if closed {
                    "attempt_closed"
                } else {
                    "attempt_opened"
                };
                if self.label != TelemetryLabel::Measured
                    || self.state_version.is_some()
                    || self.kind != expected_kind
                    || self.correlation.attempt != Some(attempt)
                {
                    return Err("telemetry_trace");
                }
            }
            TraceSource::Delegation => {
                let Some((slot, finished)) = delegation_source_ref(&self.source_ref) else {
                    return Err("telemetry_trace");
                };
                let expected_kind = if finished {
                    "subagent_finished"
                } else {
                    "subagent_started"
                };
                if self.label != TelemetryLabel::Measured
                    || self.state_version.is_some()
                    || self.kind != expected_kind
                    || self.correlation.attempt.is_none()
                    || self.correlation.subagent.as_deref() != Some(slot)
                {
                    return Err("telemetry_trace");
                }
            }
            TraceSource::CacheObservation => {
                if cache_source_ref(&self.source_ref).is_none()
                    || !matches!(
                        self.label,
                        TelemetryLabel::ProviderReported | TelemetryLabel::Estimated
                    )
                    || self.state_version.is_some()
                    || self.kind != "cache_observation"
                {
                    return Err("telemetry_trace");
                }
            }
            TraceSource::StepOutcome => {
                let Some((attempt, _seq)) = step_source_ref(&self.source_ref) else {
                    return Err("telemetry_trace");
                };
                if self.label != TelemetryLabel::Measured
                    || self.state_version.is_some()
                    || !TELEMETRY_STEP_KINDS.contains(&self.kind.as_str())
                    || self.correlation.attempt != Some(attempt)
                {
                    return Err("telemetry_trace");
                }
            }
        }
        Ok(())
    }
}

/// Bounded deterministic trace of one project task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskTrace {
    pub contract_version: u32,
    pub project_id: String,
    pub task_id: String,
    pub limit: u32,
    pub truncated: bool,
    pub entries: Vec<TaskTraceEntry>,
}

/// One waiting-reason row in fixed reason order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitingReasonTotal {
    pub reason: String,
    pub seconds: LabelledCount,
}

/// Token totals of one label. Sums stay `null` without a contributing value
/// and are never rendered as zero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenUsageByLabel {
    pub label: TelemetryLabel,
    pub records: u64,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub uncached_tokens: Option<u64>,
}

impl TokenUsageByLabel {
    fn validate(&self) -> Result<(), &'static str> {
        let sums = [
            self.input_tokens,
            self.output_tokens,
            self.reasoning_tokens,
            self.cache_read_tokens,
            self.cache_write_tokens,
            self.uncached_tokens,
        ];
        if self.label == TelemetryLabel::Unknown {
            if sums.iter().any(Option::is_some) {
                return Err("telemetry_report");
            }
            return Ok(());
        }
        if self.label == TelemetryLabel::Calculated || self.records == 0 {
            if sums.iter().any(Option::is_some) {
                return Err("telemetry_report");
            }
            return Ok(());
        }
        if sums.iter().all(Option::is_none) {
            return Err("telemetry_report");
        }
        if let (Some(input), Some(cache_read)) = (self.input_tokens, self.cache_read_tokens)
            && cache_read > input
        {
            return Err("telemetry_report");
        }
        if let (Some(output), Some(reasoning)) = (self.output_tokens, self.reasoning_tokens)
            && reasoning > output
        {
            return Err("telemetry_report");
        }
        if let (Some(input), Some(cache_read), Some(uncached)) = (
            self.input_tokens,
            self.cache_read_tokens,
            self.uncached_tokens,
        ) && uncached != input - cache_read
        {
            return Err("telemetry_report");
        }
        Ok(())
    }

    /// Builds a label row from the shared token evidence type.
    pub fn from_totals(
        label: TelemetryLabel,
        records: u64,
        totals: &crate::quota::TelemetryTokens,
    ) -> Self {
        Self {
            label,
            records,
            input_tokens: totals.input_tokens,
            output_tokens: totals.output_tokens,
            reasoning_tokens: totals.reasoning_tokens,
            cache_read_tokens: totals.cache_read_tokens,
            cache_write_tokens: totals.cache_write_tokens,
            uncached_tokens: totals.uncached_tokens,
        }
    }
}

/// Cache observation totals of one label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CacheUsageByLabel {
    pub label: TelemetryLabel,
    pub records: u64,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub uncached_input_tokens: Option<u64>,
    pub estimated_input_tokens: Option<u64>,
}

impl CacheUsageByLabel {
    fn validate(&self) -> Result<(), &'static str> {
        match self.label {
            TelemetryLabel::ProviderReported => {
                if self.estimated_input_tokens.is_some() {
                    return Err("telemetry_report");
                }
                if self.records == 0 {
                    if self.cache_read_tokens.is_some()
                        || self.cache_write_tokens.is_some()
                        || self.uncached_input_tokens.is_some()
                    {
                        return Err("telemetry_report");
                    }
                } else if self.cache_read_tokens.is_none()
                    || self.cache_write_tokens.is_none()
                    || self.uncached_input_tokens.is_none()
                {
                    return Err("telemetry_report");
                }
                Ok(())
            }
            TelemetryLabel::Estimated => {
                if self.cache_read_tokens.is_some()
                    || self.cache_write_tokens.is_some()
                    || self.uncached_input_tokens.is_some()
                {
                    return Err("telemetry_report");
                }
                if (self.records == 0) != self.estimated_input_tokens.is_none() {
                    return Err("telemetry_report");
                }
                Ok(())
            }
            _ => Err("telemetry_report"),
        }
    }
}

/// Cost sum of one `(currency, pricing_snapshot_version, label)` bucket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostUsageBucket {
    pub currency: String,
    pub pricing_snapshot_version: String,
    pub label: TelemetryLabel,
    pub records: u64,
    pub cost_micros: u64,
}

/// Record count of one cost label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LabelRecordCount {
    pub label: TelemetryLabel,
    pub records: u64,
}

/// Cost section of the usage report: separated by currency, pricing snapshot
/// version and label; unknown cost rows are counted but carry no bucket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostUsageReport {
    pub buckets: Vec<CostUsageBucket>,
    pub records_by_label: Vec<LabelRecordCount>,
}

impl CostUsageReport {
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if self.buckets.len() > MAX_TELEMETRY_COST_BUCKETS
            || self.records_by_label.len() != TELEMETRY_LABEL_ORDER.len()
        {
            return Err("telemetry_report");
        }
        for (index, row) in self.records_by_label.iter().enumerate() {
            if row.label != TELEMETRY_LABEL_ORDER[index] {
                return Err("telemetry_report");
            }
        }
        let mut previous: Option<(String, String, usize)> = None;
        let mut bucket_records = [0u64; 5];
        for bucket in &self.buckets {
            if !valid_currency(&bucket.currency)
                || !valid_pricing_version(&bucket.pricing_snapshot_version)
                || bucket.label == TelemetryLabel::Unknown
                || bucket.records == 0
            {
                return Err("telemetry_report");
            }
            let key = (
                bucket.currency.clone(),
                bucket.pricing_snapshot_version.clone(),
                label_rank(bucket.label),
            );
            if let Some(previous) = &previous
                && *previous >= key
            {
                return Err("telemetry_report");
            }
            previous = Some(key);
            bucket_records[label_rank(bucket.label)] = bucket_records[label_rank(bucket.label)]
                .checked_add(bucket.records)
                .ok_or("telemetry_report")?;
        }
        for (index, row) in self.records_by_label.iter().enumerate() {
            if row.label == TelemetryLabel::Unknown {
                continue;
            }
            if row.records != bucket_records[index] {
                return Err("telemetry_report");
            }
        }
        Ok(())
    }
}

/// One missing-evidence flag row: a fixed flag and the calculated count of
/// retained rows where the expected evidence is absent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MissingEvidenceRow {
    pub flag: String,
    pub count: LabelledCount,
}

/// Count-only retry reconciliation of one task: the attempt-mode partition
/// plus the separate per-boundary retry signals. Every attempt has exactly one
/// mode, so the four mode counts partition `attempts` and are never double
/// counted across retry, restart and handover; the boundary signals are
/// separate counts and are never added into the retry count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetryReconciliation {
    pub attempts: LabelledCount,
    pub initial_attempts: LabelledCount,
    pub retry_attempts: LabelledCount,
    pub restart_attempts: LabelledCount,
    pub handover_attempts: LabelledCount,
    pub handover_records: LabelledCount,
    pub failover_decisions: LabelledCount,
    pub failure_outcomes: LabelledCount,
    pub restart_recoveries: LabelledCount,
    pub retrying_transitions: LabelledCount,
}

impl RetryReconciliation {
    fn validate(&self) -> Result<(), &'static str> {
        let attempts = validate_summary_count(&self.attempts)?;
        let initial = validate_summary_count(&self.initial_attempts)?;
        let retry = validate_summary_count(&self.retry_attempts)?;
        let restart = validate_summary_count(&self.restart_attempts)?;
        let handover = validate_summary_count(&self.handover_attempts)?;
        let partition = initial
            .checked_add(retry)
            .and_then(|sum| sum.checked_add(restart))
            .and_then(|sum| sum.checked_add(handover))
            .ok_or("telemetry_report")?;
        if partition != attempts {
            return Err("telemetry_report");
        }
        for count in [
            &self.handover_records,
            &self.failover_decisions,
            &self.failure_outcomes,
            &self.restart_recoveries,
            &self.retrying_transitions,
        ] {
            validate_summary_count(count)?;
        }
        Ok(())
    }
}

/// Labelled usage report of one project task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageReport {
    pub contract_version: u32,
    pub project_id: String,
    pub task_id: String,
    pub elapsed_seconds: LabelledCount,
    pub waiting_seconds: LabelledCount,
    pub waiting_by_reason: Vec<WaitingReasonTotal>,
    pub token_totals: Vec<TokenUsageByLabel>,
    pub cache_observations: Vec<CacheUsageByLabel>,
    pub cache_hit_rate_percent: LabelledCount,
    pub requested_effort: LabelledText,
    pub effective_effort: LabelledText,
    pub cost: CostUsageReport,
    pub task_outcome: LabelledText,
    pub attempts: LabelledCount,
    pub retries: LabelledCount,
    pub restarts: LabelledCount,
    pub tool_calls: LabelledCount,
    pub errors: LabelledCount,
    pub timeouts: LabelledCount,
    pub compressions: LabelledCount,
    /// Active compression-compatibility signals in the task's project plus the
    /// active saturation markers applying to the task; counts only.
    pub compression_signals: LabelledCount,
    pub checkpoints: LabelledCount,
    pub rotations: LabelledCount,
    pub failovers: LabelledCount,
    pub confirmed_effects: LabelledCount,
    pub rejected_effects: LabelledCount,
    pub uncertain_effects: LabelledCount,
    pub subagent_spans: LabelledCount,
    pub subagent_open: LabelledCount,
    pub subagent_aggregate_seconds: LabelledCount,
    pub subagent_parallel_seconds: LabelledCount,
    /// Fixed-order count-only flags where expected evidence is absent over the
    /// retained rows.
    pub missing_evidence: Vec<MissingEvidenceRow>,
    /// Attempt-mode partition and per-boundary retry signals.
    pub retry_reconciliation: RetryReconciliation,
}

pub(crate) fn validate_summary_count(count: &LabelledCount) -> Result<u64, &'static str> {
    if count.label != TelemetryLabel::Calculated {
        return Err("telemetry_report");
    }
    count.value.ok_or("telemetry_report")
}

impl UsageReport {
    /// Fail-closed validation of every report invariant. Returns the fixed
    /// label `telemetry_report` for any violation.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.contract_version != TELEMETRY_CONTRACT_VERSION
            || !valid_telemetry_token(&self.project_id, MAX_TELEMETRY_CORRELATION_CHARS)
            || !valid_telemetry_token(&self.task_id, MAX_TELEMETRY_CORRELATION_CHARS)
        {
            return Err("telemetry_report");
        }
        self.elapsed_seconds
            .validate_label(&[TelemetryLabel::Calculated, TelemetryLabel::Unknown])?;
        self.waiting_seconds
            .validate_label(&[TelemetryLabel::Calculated, TelemetryLabel::Unknown])?;
        if self.waiting_by_reason.len() != TELEMETRY_WAITING_REASONS.len() {
            return Err("telemetry_report");
        }
        let waiting_unknown = self.waiting_seconds.label == TelemetryLabel::Unknown;
        for (index, row) in self.waiting_by_reason.iter().enumerate() {
            if row.reason != TELEMETRY_WAITING_REASONS[index] {
                return Err("telemetry_report");
            }
            row.seconds
                .validate_label(&[TelemetryLabel::Calculated, TelemetryLabel::Unknown])?;
            if (row.seconds.label == TelemetryLabel::Unknown) != waiting_unknown {
                return Err("telemetry_report");
            }
        }
        if !waiting_unknown {
            let total: u64 = self
                .waiting_by_reason
                .iter()
                .map(|row| row.seconds.value.unwrap_or(0))
                .try_fold(0u64, |acc, value| acc.checked_add(value))
                .ok_or("telemetry_report")?;
            if self.waiting_seconds.value != Some(total) {
                return Err("telemetry_report");
            }
        }
        if self.token_totals.len() != TELEMETRY_LABEL_ORDER.len() {
            return Err("telemetry_report");
        }
        for (index, row) in self.token_totals.iter().enumerate() {
            if row.label != TELEMETRY_LABEL_ORDER[index] {
                return Err("telemetry_report");
            }
            row.validate()?;
        }
        if self.cache_observations.len() != TELEMETRY_CACHE_LABELS.len() {
            return Err("telemetry_report");
        }
        for (index, row) in self.cache_observations.iter().enumerate() {
            if row.label != TELEMETRY_CACHE_LABELS[index] {
                return Err("telemetry_report");
            }
            row.validate()?;
        }
        self.cache_hit_rate_percent
            .validate_label(&[TelemetryLabel::Calculated, TelemetryLabel::Unknown])?;
        let provider_cache = &self.cache_observations[0];
        let expected_rate = if provider_cache.records == 0 {
            None
        } else {
            let cache_read = provider_cache.cache_read_tokens.ok_or("telemetry_report")?;
            let uncached = provider_cache
                .uncached_input_tokens
                .ok_or("telemetry_report")?;
            let denominator = cache_read.checked_add(uncached).ok_or("telemetry_report")?;
            if denominator == 0 {
                None
            } else {
                let rate = (u128::from(cache_read) * 100) / u128::from(denominator);
                Some(u64::try_from(rate).map_err(|_| "telemetry_report")?)
            }
        };
        match (
            self.cache_hit_rate_percent.label,
            self.cache_hit_rate_percent.value,
            expected_rate,
        ) {
            (TelemetryLabel::Unknown, None, None) => {}
            (TelemetryLabel::Calculated, Some(actual), Some(expected)) if actual == expected => {}
            _ => return Err("telemetry_report"),
        }
        self.requested_effort.validate()?;
        if self.requested_effort.label != TelemetryLabel::Unknown {
            return Err("telemetry_report");
        }
        self.effective_effort.validate()?;
        if !matches!(
            self.effective_effort.label,
            TelemetryLabel::Measured | TelemetryLabel::Unknown
        ) {
            return Err("telemetry_report");
        }
        self.cost.validate()?;
        self.task_outcome.validate()?;
        match (self.task_outcome.label, self.task_outcome.value.as_deref()) {
            (TelemetryLabel::Measured, Some("completed"))
            | (TelemetryLabel::Measured, Some("failed"))
            | (TelemetryLabel::Measured, Some("cancelled"))
            | (TelemetryLabel::Unknown, None) => {}
            _ => return Err("telemetry_report"),
        }
        let _ = validate_summary_count(&self.attempts)?;
        let _ = validate_summary_count(&self.retries)?;
        let _ = validate_summary_count(&self.restarts)?;
        let _ = validate_summary_count(&self.tool_calls)?;
        let _ = validate_summary_count(&self.errors)?;
        let _ = validate_summary_count(&self.timeouts)?;
        let _ = validate_summary_count(&self.compressions)?;
        let _ = validate_summary_count(&self.compression_signals)?;
        let _ = validate_summary_count(&self.checkpoints)?;
        let _ = validate_summary_count(&self.rotations)?;
        let _ = validate_summary_count(&self.failovers)?;
        let _ = validate_summary_count(&self.confirmed_effects)?;
        let _ = validate_summary_count(&self.rejected_effects)?;
        let _ = validate_summary_count(&self.uncertain_effects)?;
        let _ = validate_summary_count(&self.subagent_spans)?;
        let _ = validate_summary_count(&self.subagent_open)?;
        for seconds in [
            &self.subagent_aggregate_seconds,
            &self.subagent_parallel_seconds,
        ] {
            seconds.validate_label(&[TelemetryLabel::Calculated, TelemetryLabel::Unknown])?;
        }
        let subagent_unknown = self.subagent_aggregate_seconds.label == TelemetryLabel::Unknown;
        if subagent_unknown != (self.subagent_parallel_seconds.label == TelemetryLabel::Unknown) {
            return Err("telemetry_report");
        }
        if self.subagent_spans.value == Some(0) && !subagent_unknown {
            return Err("telemetry_report");
        }
        if self.missing_evidence.len() != TELEMETRY_MISSING_EVIDENCE_FLAGS.len() {
            return Err("telemetry_report");
        }
        for (index, row) in self.missing_evidence.iter().enumerate() {
            if row.flag != TELEMETRY_MISSING_EVIDENCE_FLAGS[index] {
                return Err("telemetry_report");
            }
            let _ = validate_summary_count(&row.count)?;
        }
        self.retry_reconciliation.validate()?;
        if self.retry_reconciliation.attempts.value != self.attempts.value
            || self.retry_reconciliation.retry_attempts.value != self.retries.value
            || self.retry_reconciliation.restart_attempts.value != self.restarts.value
        {
            return Err("telemetry_report");
        }
        Ok(())
    }
}

/// Export format label; version 1 defines only `json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelemetryExportFormat {
    Json,
}

impl TelemetryExportFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
        }
    }
}

/// Single exported telemetry document: one bounded task trace and its labelled
/// usage report. The export persists nothing and carries no payload bodies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetryExport {
    pub contract_version: u32,
    pub export_format: TelemetryExportFormat,
    pub project_id: String,
    pub task_id: String,
    pub trace: TaskTrace,
    pub usage_report: UsageReport,
}

/// Result of one bounded, explicit task-event retention/deletion call. The
/// report carries counts only; a dry-run never mutates the database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetryPruneReport {
    pub contract_version: u32,
    pub project_id: String,
    pub task_id: String,
    pub before_unix_seconds: i64,
    pub max_rows: u32,
    pub dry_run: bool,
    pub eligible_events: u64,
    pub pruned_events: u64,
    pub eligible_cost_evidence: u64,
    pub cutoff_seq: Option<u64>,
    pub retention_floor_min_seq: Option<u64>,
}

impl TelemetryPruneReport {
    /// Fail-closed validation of every prune report invariant. Returns the
    /// fixed label `telemetry_prune` for any violation.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.contract_version != TELEMETRY_CONTRACT_VERSION
            || !valid_telemetry_token(&self.project_id, MAX_TELEMETRY_CORRELATION_CHARS)
            || !valid_telemetry_token(&self.task_id, MAX_TELEMETRY_CORRELATION_CHARS)
            || self.before_unix_seconds <= 0
            || self.max_rows != MAX_TELEMETRY_PRUNE_ROWS
            || self.eligible_events > u64::from(MAX_TELEMETRY_PRUNE_ROWS)
            || self.eligible_cost_evidence > self.eligible_events
        {
            return Err("telemetry_prune");
        }
        if self.dry_run {
            if self.pruned_events != 0 {
                return Err("telemetry_prune");
            }
        } else if self.pruned_events != self.eligible_events {
            return Err("telemetry_prune");
        }
        let has_cutoff = self.cutoff_seq.is_some();
        if has_cutoff != (self.eligible_events > 0) {
            return Err("telemetry_prune");
        }
        if self.cutoff_seq == Some(0) {
            return Err("telemetry_prune");
        }
        if self.pruned_events > 0 {
            let Some(floor) = self.retention_floor_min_seq else {
                return Err("telemetry_prune");
            };
            let Some(cutoff) = self.cutoff_seq else {
                return Err("telemetry_prune");
            };
            if floor < cutoff {
                return Err("telemetry_prune");
            }
        }
        Ok(())
    }
}

/// Fail-closed validation of a bounded retention/deletion report.
pub fn validate_telemetry_prune_report(report: &TelemetryPruneReport) -> Result<(), &'static str> {
    report.validate()
}

/// Fixed table order of one bounded non-event prune report and its audit
/// detail: the eight task-scoped non-event telemetry tables plus the two
/// delegation dependents that must be removed before their slots.
pub const TELEMETRY_NON_EVENT_PRUNE_TABLES: [&str; 10] = [
    "task_attempts",
    "task_delegations",
    "delegation_receipts",
    "checkpoint_delegation_links",
    "task_handovers",
    "step_outcomes",
    "context_cache_observations",
    "route_selection_explanations",
    "failover_decisions",
    "extension_worker_runs",
];

/// One per-table row of a bounded non-event prune report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NonEventPruneTableRow {
    pub table: String,
    pub eligible: u64,
    pub pruned: u64,
}

/// Result of one bounded, explicit non-event retention/deletion call over the
/// non-event telemetry tables of one task. Counts only; a dry-run never
/// mutates the database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetryNonEventPruneReport {
    pub contract_version: u32,
    pub project_id: String,
    pub task_id: String,
    pub before_unix_seconds: i64,
    pub max_rows: u32,
    pub dry_run: bool,
    pub eligible_rows: u64,
    pub pruned_rows: u64,
    pub tables: Vec<NonEventPruneTableRow>,
}

impl TelemetryNonEventPruneReport {
    /// Fail-closed validation of every non-event prune report invariant.
    /// Returns the fixed label `telemetry_prune` for any violation.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.contract_version != TELEMETRY_CONTRACT_VERSION
            || !valid_telemetry_token(&self.project_id, MAX_TELEMETRY_CORRELATION_CHARS)
            || !valid_telemetry_token(&self.task_id, MAX_TELEMETRY_CORRELATION_CHARS)
            || self.before_unix_seconds <= 0
            || self.max_rows != MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS
            || self.eligible_rows > u64::from(MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS)
            || self.tables.len() != TELEMETRY_NON_EVENT_PRUNE_TABLES.len()
        {
            return Err("telemetry_prune");
        }
        if self.dry_run {
            if self.pruned_rows != 0 {
                return Err("telemetry_prune");
            }
        } else if self.pruned_rows != self.eligible_rows {
            return Err("telemetry_prune");
        }
        let mut eligible_sum = 0u64;
        let mut pruned_sum = 0u64;
        for (index, row) in self.tables.iter().enumerate() {
            if row.table != TELEMETRY_NON_EVENT_PRUNE_TABLES[index] {
                return Err("telemetry_prune");
            }
            eligible_sum = eligible_sum
                .checked_add(row.eligible)
                .ok_or("telemetry_prune")?;
            pruned_sum = pruned_sum
                .checked_add(row.pruned)
                .ok_or("telemetry_prune")?;
            let expected_pruned = if self.dry_run { 0 } else { row.eligible };
            if row.pruned != expected_pruned {
                return Err("telemetry_prune");
            }
        }
        if eligible_sum != self.eligible_rows || pruned_sum != self.pruned_rows {
            return Err("telemetry_prune");
        }
        Ok(())
    }
}

/// Fail-closed validation of a bounded non-event retention/deletion report.
pub fn validate_telemetry_non_event_prune_report(
    report: &TelemetryNonEventPruneReport,
) -> Result<(), &'static str> {
    report.validate()
}

/// Opt-in per-task retention schedule record: disabled by default (no row) and
/// applied only by an explicit bounded single tick. Never runs on a timer or
/// in the background.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetryRetentionSchedule {
    pub contract_version: u32,
    pub project_id: String,
    pub task_id: String,
    pub max_age_seconds: u64,
    pub interval_seconds: u64,
    pub next_due_at: u64,
    pub last_tick_at: Option<u64>,
    pub tick_count: u64,
    pub schedule_version: u64,
    pub updated_at: u64,
}

impl TelemetryRetentionSchedule {
    /// Fail-closed validation of every schedule record invariant. Returns the
    /// fixed label `telemetry_schedule` for any violation.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.contract_version != TELEMETRY_CONTRACT_VERSION
            || !valid_telemetry_token(&self.project_id, MAX_TELEMETRY_CORRELATION_CHARS)
            || !valid_telemetry_token(&self.task_id, MAX_TELEMETRY_CORRELATION_CHARS)
            || self.max_age_seconds == 0
            || self.max_age_seconds > MAX_TELEMETRY_RETENTION_AGE_SECONDS
            || self.interval_seconds == 0
            || self.interval_seconds > MAX_TELEMETRY_RETENTION_AGE_SECONDS
            || self.schedule_version == 0
            || self.last_tick_at.is_some() != (self.tick_count > 0)
        {
            return Err("telemetry_schedule");
        }
        if let Some(last_tick_at) = self.last_tick_at
            && last_tick_at > self.updated_at
        {
            return Err("telemetry_schedule");
        }
        if self.updated_at.checked_add(self.interval_seconds) != Some(self.next_due_at) {
            return Err("telemetry_schedule");
        }
        Ok(())
    }
}

/// Fail-closed validation of a retention schedule record.
pub fn validate_telemetry_retention_schedule(
    schedule: &TelemetryRetentionSchedule,
) -> Result<(), &'static str> {
    schedule.validate()
}

/// Status of one explicit bounded schedule tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleTickStatus {
    Disabled,
    NotDue,
    Ticked,
}

impl ScheduleTickStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::NotDue => "not_due",
            Self::Ticked => "ticked",
        }
    }
}

/// Result of one explicit bounded schedule tick: `disabled` without a schedule
/// row, `not_due` before `next_due_at`, or `ticked` for one bounded non-event
/// cleanup with the schedule advance committed in the same transaction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetryScheduleTickReport {
    pub contract_version: u32,
    pub project_id: String,
    pub task_id: String,
    pub now_unix_seconds: u64,
    pub status: ScheduleTickStatus,
    pub eligible_rows: u64,
    pub pruned_rows: u64,
    pub next_due_at: Option<u64>,
    pub tick_count: Option<u64>,
}

impl TelemetryScheduleTickReport {
    /// Fail-closed validation of one schedule tick report. Returns the fixed
    /// label `telemetry_schedule` for any violation.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.contract_version != TELEMETRY_CONTRACT_VERSION
            || !valid_telemetry_token(&self.project_id, MAX_TELEMETRY_CORRELATION_CHARS)
            || !valid_telemetry_token(&self.task_id, MAX_TELEMETRY_CORRELATION_CHARS)
        {
            return Err("telemetry_schedule");
        }
        match self.status {
            ScheduleTickStatus::Disabled => {
                if self.eligible_rows != 0
                    || self.pruned_rows != 0
                    || self.next_due_at.is_some()
                    || self.tick_count.is_some()
                {
                    return Err("telemetry_schedule");
                }
            }
            ScheduleTickStatus::NotDue => {
                if self.eligible_rows != 0
                    || self.pruned_rows != 0
                    || self.next_due_at.is_none()
                    || self.tick_count.is_none()
                {
                    return Err("telemetry_schedule");
                }
            }
            ScheduleTickStatus::Ticked => {
                if self.eligible_rows > u64::from(MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS)
                    || self.pruned_rows != self.eligible_rows
                    || self.next_due_at.is_none()
                    || self.tick_count.is_none_or(|count| count == 0)
                {
                    return Err("telemetry_schedule");
                }
            }
        }
        Ok(())
    }
}

/// Fail-closed validation of a schedule tick report.
pub fn validate_telemetry_schedule_tick_report(
    report: &TelemetryScheduleTickReport,
) -> Result<(), &'static str> {
    report.validate()
}

/// Per-project telemetry retention policy: one explicit maximum event age
/// bound with a monotonically increasing version. Stored in one row per
/// project; it never applies itself on a schedule and never deletes events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetryRetentionPolicy {
    pub contract_version: u32,
    pub project_id: String,
    pub max_event_age_seconds: u64,
    pub policy_version: u64,
    pub updated_at: i64,
}

impl TelemetryRetentionPolicy {
    /// Fail-closed validation of every retention policy invariant. Returns the
    /// fixed label `telemetry_policy` for any violation.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.contract_version != TELEMETRY_CONTRACT_VERSION
            || !valid_telemetry_token(&self.project_id, MAX_TELEMETRY_CORRELATION_CHARS)
            || self.max_event_age_seconds == 0
            || self.max_event_age_seconds > MAX_TELEMETRY_RETENTION_AGE_SECONDS
            || self.policy_version == 0
            || self.updated_at < 0
        {
            return Err("telemetry_policy");
        }
        Ok(())
    }
}

/// Fail-closed validation of a per-project telemetry retention policy record.
pub fn validate_telemetry_retention_policy(
    policy: &TelemetryRetentionPolicy,
) -> Result<(), &'static str> {
    policy.validate()
}

/// Resolves the retention cutoff bound `now_unix_seconds -
/// max_event_age_seconds`. Returns `None` when the resolved bound is not
/// positive; callers validate the policy record first.
pub fn telemetry_retention_cutoff(
    now_unix_seconds: i64,
    max_event_age_seconds: u64,
) -> Option<i64> {
    let age = i64::try_from(max_event_age_seconds).ok()?;
    let bound = now_unix_seconds.checked_sub(age)?;
    (bound > 0).then_some(bound)
}

/// Within-source ordering key for entries with equal recorded timestamps:
/// event seq; attempt number with opened before closed; delegation started
/// before finished, then slot; observation seq; step outcome seq.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum WithinSourceOrder {
    Event(u64),
    Attempt(u32, u8),
    Delegation(u8, String),
    CacheObservation(u64),
    StepOutcome(u64),
}

fn within_source_order(entry: &TaskTraceEntry) -> Option<WithinSourceOrder> {
    match entry.source {
        TraceSource::Event => Some(WithinSourceOrder::Event(event_source_ref(
            &entry.source_ref,
        )?)),
        TraceSource::Attempt => {
            let (attempt, closed) = attempt_source_ref(&entry.source_ref)?;
            Some(WithinSourceOrder::Attempt(attempt, u8::from(closed)))
        }
        TraceSource::Delegation => {
            let (slot, finished) = delegation_source_ref(&entry.source_ref)?;
            Some(WithinSourceOrder::Delegation(
                u8::from(finished),
                slot.to_string(),
            ))
        }
        TraceSource::CacheObservation => Some(WithinSourceOrder::CacheObservation(
            cache_source_ref(&entry.source_ref)?,
        )),
        TraceSource::StepOutcome => Some(WithinSourceOrder::StepOutcome(
            step_source_ref(&entry.source_ref)?.1,
        )),
    }
}

fn validate_trace(trace: &TaskTrace) -> Result<(), &'static str> {
    if trace.contract_version != TELEMETRY_CONTRACT_VERSION
        || !valid_telemetry_token(&trace.project_id, MAX_TELEMETRY_CORRELATION_CHARS)
        || !valid_telemetry_token(&trace.task_id, MAX_TELEMETRY_CORRELATION_CHARS)
        || trace.limit == 0
        || trace.limit > MAX_TELEMETRY_TRACE_LIMIT
        || trace.entries.len() > trace.limit as usize
    {
        return Err("telemetry_trace");
    }
    if trace.truncated && trace.entries.len() != trace.limit as usize {
        return Err("telemetry_trace");
    }
    let mut seen_refs: Vec<&str> = Vec::with_capacity(trace.entries.len());
    let mut previous_key: Option<(i64, usize)> = None;
    let mut previous_within: Option<(i64, TraceSource, WithinSourceOrder)> = None;
    for (index, entry) in trace.entries.iter().enumerate() {
        entry.validate()?;
        if entry.ordinal != index as u64 + 1 {
            return Err("telemetry_trace");
        }
        if entry.correlation.project_id != trace.project_id
            || entry.correlation.task_id != trace.task_id
        {
            return Err("telemetry_trace");
        }
        if seen_refs.contains(&entry.source_ref.as_str()) {
            return Err("telemetry_trace");
        }
        seen_refs.push(entry.source_ref.as_str());
        let key = (entry.recorded_at, entry.source.rank());
        if let Some(previous) = previous_key
            && previous > key
        {
            return Err("telemetry_trace");
        }
        previous_key = Some(key);
        let order = within_source_order(entry).ok_or("telemetry_trace")?;
        if let Some((previous_at, previous_source, previous_order)) = &previous_within
            && *previous_at == entry.recorded_at
            && *previous_source == entry.source
            && *previous_order >= order
        {
            return Err("telemetry_trace");
        }
        previous_within = Some((entry.recorded_at, entry.source, order));
    }
    Ok(())
}

fn validate_export(export: &TelemetryExport) -> Result<(), &'static str> {
    if export.contract_version != TELEMETRY_CONTRACT_VERSION
        || export.export_format != TelemetryExportFormat::Json
        || !valid_telemetry_token(&export.project_id, MAX_TELEMETRY_CORRELATION_CHARS)
        || !valid_telemetry_token(&export.task_id, MAX_TELEMETRY_CORRELATION_CHARS)
    {
        return Err("telemetry_export");
    }
    validate_trace(&export.trace).map_err(|_| "telemetry_export")?;
    export
        .usage_report
        .validate()
        .map_err(|_| "telemetry_export")?;
    if export.trace.project_id != export.project_id
        || export.trace.task_id != export.task_id
        || export.usage_report.project_id != export.project_id
        || export.usage_report.task_id != export.task_id
    {
        return Err("telemetry_export");
    }
    Ok(())
}

/// Validates a task trace's every invariant; returns `telemetry_trace`.
pub fn validate_task_trace(trace: &TaskTrace) -> Result<(), &'static str> {
    validate_trace(trace)
}

/// Validates a usage report's every invariant; returns `telemetry_report`.
pub fn validate_usage_report(report: &UsageReport) -> Result<(), &'static str> {
    report.validate()
}

/// Validates an export's ids, format and inner records; returns
/// `telemetry_export`.
pub fn validate_telemetry_export(export: &TelemetryExport) -> Result<(), &'static str> {
    validate_export(export)
}

/// Upper bound for the filter rows of one project analytics read model.
pub const MAX_ANALYTICS_FILTERS: usize = 8;
/// Upper bound for the metric rows of one analytics category.
pub const MAX_ANALYTICS_METRICS_PER_CATEGORY: usize = 8;
/// Upper bound for the drill-down rows of one analytics category.
pub const MAX_ANALYTICS_BREAKDOWN_ROWS: usize = 16;

/// The 11 Round 9 Q156 analytics categories in fixed order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalyticsCategory {
    Overview,
    Tasks,
    Models,
    Providers,
    Agents,
    Context,
    Skills,
    Tools,
    Financial,
    Optimization,
    SystemResources,
}

pub const ANALYTICS_CATEGORY_ORDER: [AnalyticsCategory; 11] = [
    AnalyticsCategory::Overview,
    AnalyticsCategory::Tasks,
    AnalyticsCategory::Models,
    AnalyticsCategory::Providers,
    AnalyticsCategory::Agents,
    AnalyticsCategory::Context,
    AnalyticsCategory::Skills,
    AnalyticsCategory::Tools,
    AnalyticsCategory::Financial,
    AnalyticsCategory::Optimization,
    AnalyticsCategory::SystemResources,
];

impl AnalyticsCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Tasks => "tasks",
            Self::Models => "models",
            Self::Providers => "providers",
            Self::Agents => "agents",
            Self::Context => "context",
            Self::Skills => "skills",
            Self::Tools => "tools",
            Self::Financial => "financial",
            Self::Optimization => "optimization",
            Self::SystemResources => "system_resources",
        }
    }
}

/// Fixed metric vocabulary, shared with the WP12 analytics view contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalyticsMetricId {
    Records,
    TasksCompleted,
    TasksFailed,
    Attempts,
    Retries,
    ElapsedSeconds,
    WaitingSeconds,
    InputTokens,
    OutputTokens,
    CacheReadTokens,
    ToolCalls,
    Errors,
    CostMicros,
    CacheHitRatePercent,
    ContextRotations,
    WorkerRuns,
    OptimizationProposals,
    ResourceSeconds,
}

pub const ANALYTICS_METRIC_ORDER: [AnalyticsMetricId; 18] = [
    AnalyticsMetricId::Records,
    AnalyticsMetricId::TasksCompleted,
    AnalyticsMetricId::TasksFailed,
    AnalyticsMetricId::Attempts,
    AnalyticsMetricId::Retries,
    AnalyticsMetricId::ElapsedSeconds,
    AnalyticsMetricId::WaitingSeconds,
    AnalyticsMetricId::InputTokens,
    AnalyticsMetricId::OutputTokens,
    AnalyticsMetricId::CacheReadTokens,
    AnalyticsMetricId::ToolCalls,
    AnalyticsMetricId::Errors,
    AnalyticsMetricId::CostMicros,
    AnalyticsMetricId::CacheHitRatePercent,
    AnalyticsMetricId::ContextRotations,
    AnalyticsMetricId::WorkerRuns,
    AnalyticsMetricId::OptimizationProposals,
    AnalyticsMetricId::ResourceSeconds,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalyticsUnit {
    Count,
    Tokens,
    Micros,
    Seconds,
    Percent,
}

impl AnalyticsUnit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Count => "count",
            Self::Tokens => "tokens",
            Self::Micros => "micros",
            Self::Seconds => "seconds",
            Self::Percent => "percent",
        }
    }
}

impl AnalyticsMetricId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Records => "records",
            Self::TasksCompleted => "tasks_completed",
            Self::TasksFailed => "tasks_failed",
            Self::Attempts => "attempts",
            Self::Retries => "retries",
            Self::ElapsedSeconds => "elapsed_seconds",
            Self::WaitingSeconds => "waiting_seconds",
            Self::InputTokens => "input_tokens",
            Self::OutputTokens => "output_tokens",
            Self::CacheReadTokens => "cache_read_tokens",
            Self::ToolCalls => "tool_calls",
            Self::Errors => "errors",
            Self::CostMicros => "cost_micros",
            Self::CacheHitRatePercent => "cache_hit_rate_percent",
            Self::ContextRotations => "context_rotations",
            Self::WorkerRuns => "worker_runs",
            Self::OptimizationProposals => "optimization_proposals",
            Self::ResourceSeconds => "resource_seconds",
        }
    }

    /// The fixed documented unit of the metric.
    pub fn unit(self) -> AnalyticsUnit {
        match self {
            Self::InputTokens | Self::OutputTokens | Self::CacheReadTokens => AnalyticsUnit::Tokens,
            Self::CostMicros => AnalyticsUnit::Micros,
            Self::ElapsedSeconds | Self::WaitingSeconds | Self::ResourceSeconds => {
                AnalyticsUnit::Seconds
            }
            Self::CacheHitRatePercent => AnalyticsUnit::Percent,
            _ => AnalyticsUnit::Count,
        }
    }
}

/// Fixed filter dimension vocabulary in order. Contract 8 supports
/// `task_status`, `provider`, `model` and `task`; `agent`, `tool` and
/// `extension` are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalyticsFilterDimension {
    Provider,
    Model,
    Agent,
    Tool,
    Extension,
    TaskStatus,
    Task,
}

impl AnalyticsFilterDimension {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Provider => "provider",
            Self::Model => "model",
            Self::Agent => "agent",
            Self::Tool => "tool",
            Self::Extension => "extension",
            Self::TaskStatus => "task_status",
            Self::Task => "task",
        }
    }
}

impl FromStr for AnalyticsFilterDimension {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        [
            Self::Provider,
            Self::Model,
            Self::Agent,
            Self::Tool,
            Self::Extension,
            Self::TaskStatus,
            Self::Task,
        ]
        .into_iter()
        .find(|dimension| dimension.as_str() == value)
        .ok_or("telemetry_analytics_filter")
    }
}

/// Half-open window `[start_at, end_at)` in unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsWindow {
    pub start_at: i64,
    pub end_at: i64,
}

impl AnalyticsWindow {
    pub fn contains(&self, at: i64) -> bool {
        at >= self.start_at && at < self.end_at
    }

    fn is_valid(&self) -> bool {
        self.start_at >= 0 && self.start_at < self.end_at
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsFilter {
    pub dimension: AnalyticsFilterDimension,
    pub value: String,
}

/// Validated input of one project analytics read model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyticsRequest {
    pub project_id: String,
    pub captured_at: i64,
    pub window: AnalyticsWindow,
    pub comparison: Option<AnalyticsWindow>,
    pub filters: Vec<AnalyticsFilter>,
}

impl AnalyticsRequest {
    /// Fail-closed input validation: `telemetry_analytics` for a malformed
    /// request, then `telemetry_analytics_filter` for an unsupported filter.
    pub fn validate(&self) -> Result<(), &'static str> {
        validate_analytics_scope(
            &self.project_id,
            self.captured_at,
            self.window,
            self.comparison,
            &self.filters,
        )
    }
}

fn validate_analytics_scope(
    project_id: &str,
    captured_at: i64,
    window: AnalyticsWindow,
    comparison: Option<AnalyticsWindow>,
    filters: &[AnalyticsFilter],
) -> Result<(), &'static str> {
    const INVALID: &str = "telemetry_analytics";
    if !valid_telemetry_token(project_id, MAX_TELEMETRY_CORRELATION_CHARS)
        || project_id == "global"
        || captured_at < 0
        || !window.is_valid()
        || window.end_at > captured_at
        || comparison.is_some_and(|earlier| !earlier.is_valid() || earlier.end_at > window.start_at)
        || filters.len() > MAX_ANALYTICS_FILTERS
    {
        return Err(INVALID);
    }
    let valid_value = |value: &str| {
        !value.is_empty()
            && value.len() <= MAX_TELEMETRY_CORRELATION_CHARS
            && value.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'/' | b'@' | b'-')
            })
    };
    if !filters.iter().all(|filter| valid_value(&filter.value))
        || !filters
            .windows(2)
            .all(|pair| (pair[0].dimension, &pair[0].value) < (pair[1].dimension, &pair[1].value))
    {
        return Err(INVALID);
    }
    if filters.iter().any(|filter| match filter.dimension {
        AnalyticsFilterDimension::TaskStatus => TaskStatus::from_str(&filter.value).is_err(),
        AnalyticsFilterDimension::Provider
        | AnalyticsFilterDimension::Model
        | AnalyticsFilterDimension::Task => {
            !valid_telemetry_token(&filter.value, MAX_TELEMETRY_CORRELATION_CHARS)
        }
        AnalyticsFilterDimension::Agent
        | AnalyticsFilterDimension::Tool
        | AnalyticsFilterDimension::Extension => true,
    }) {
        return Err("telemetry_analytics_filter");
    }
    Ok(())
}

/// One metric with per-label totals; labels never merge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsMetric {
    pub id: AnalyticsMetricId,
    pub unit: AnalyticsUnit,
    pub totals: Vec<LabelledCount>,
    pub comparison: Vec<LabelledCount>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsBreakdownRow {
    pub key: String,
    pub label: TelemetryLabel,
    pub value: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsCategoryRow {
    pub category: AnalyticsCategory,
    pub metrics: Vec<AnalyticsMetric>,
    pub breakdown: Vec<AnalyticsBreakdownRow>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsReadModel {
    pub contract_version: u32,
    pub project_id: String,
    pub captured_at: i64,
    pub window: AnalyticsWindow,
    pub comparison: Option<AnalyticsWindow>,
    pub filters: Vec<AnalyticsFilter>,
    pub categories: Vec<AnalyticsCategoryRow>,
}

impl AnalyticsReadModel {
    /// Fail-closed record validation; returns `telemetry_analytics` or
    /// `telemetry_analytics_filter`.
    pub fn validate(&self) -> Result<(), &'static str> {
        const INVALID: &str = "telemetry_analytics";
        validate_analytics_scope(
            &self.project_id,
            self.captured_at,
            self.window,
            self.comparison,
            &self.filters,
        )?;
        if self.contract_version != TELEMETRY_CONTRACT_VERSION
            || !self
                .categories
                .iter()
                .map(|row| row.category)
                .eq(ANALYTICS_CATEGORY_ORDER)
        {
            return Err(INVALID);
        }
        let valid_totals = |totals: &[LabelledCount]| {
            totals.iter().all(|total| total.validate().is_ok())
                && totals
                    .windows(2)
                    .all(|pair| label_rank(pair[0].label) < label_rank(pair[1].label))
        };
        for row in &self.categories {
            if row.metrics.len() > MAX_ANALYTICS_METRICS_PER_CATEGORY
                || !row
                    .metrics
                    .windows(2)
                    .all(|pair| (pair[0].id as usize) < (pair[1].id as usize))
                || !row.metrics.iter().all(|metric| {
                    metric.unit == metric.id.unit()
                        && valid_totals(&metric.totals)
                        && valid_totals(&metric.comparison)
                        && (self.comparison.is_some() || metric.comparison.is_empty())
                        && !(metric.totals.is_empty() && metric.comparison.is_empty())
                })
                || row.breakdown.len() > MAX_ANALYTICS_BREAKDOWN_ROWS
                || row.truncated != (row.breakdown.len() == MAX_ANALYTICS_BREAKDOWN_ROWS)
                || !row
                    .breakdown
                    .windows(2)
                    .all(|pair| pair[0].key < pair[1].key)
                || !row.breakdown.iter().all(|entry| {
                    valid_telemetry_token(&entry.key, MAX_TELEMETRY_CORRELATION_CHARS)
                        && LabelledCount {
                            label: entry.label,
                            value: entry.value,
                        }
                        .validate()
                        .is_ok()
                })
            {
                return Err(INVALID);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TELEMETRY_CONTRACT_VERSION;

    fn entry(ordinal: u64, source: TraceSource, source_ref: &str, kind: &str) -> TaskTraceEntry {
        let attempt = match source {
            TraceSource::Event | TraceSource::CacheObservation => None,
            TraceSource::Attempt => attempt_source_ref(source_ref).map(|(attempt, _)| attempt),
            TraceSource::Delegation => Some(1),
            TraceSource::StepOutcome => step_source_ref(source_ref).map(|(attempt, _)| attempt),
        };
        let subagent = match source {
            TraceSource::Delegation => {
                delegation_source_ref(source_ref).map(|(slot, _)| slot.to_string())
            }
            _ => None,
        };
        let tool =
            (source == TraceSource::StepOutcome && kind == "tool_call").then(|| "fp-1".to_string());
        TaskTraceEntry {
            ordinal,
            source,
            source_ref: source_ref.to_string(),
            kind: kind.to_string(),
            label: if source == TraceSource::CacheObservation {
                TelemetryLabel::ProviderReported
            } else {
                TelemetryLabel::Measured
            },
            recorded_at: 100 + ordinal as i64,
            state_version: (source == TraceSource::Event).then_some(1),
            correlation: TraceCorrelation {
                project_id: "project-a".to_string(),
                task_id: "task-1".to_string(),
                attempt,
                session: None,
                phase: TracePhase::Queue,
                request: None,
                tool,
                subagent,
                workflow: None,
            },
        }
    }

    fn minimal_report() -> UsageReport {
        UsageReport {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: "project-a".to_string(),
            task_id: "task-1".to_string(),
            elapsed_seconds: LabelledCount::calculated(60),
            waiting_seconds: LabelledCount::calculated(0),
            waiting_by_reason: TELEMETRY_WAITING_REASONS
                .iter()
                .map(|reason| WaitingReasonTotal {
                    reason: (*reason).to_string(),
                    seconds: LabelledCount::calculated(0),
                })
                .collect(),
            token_totals: TELEMETRY_LABEL_ORDER
                .iter()
                .map(|label| TokenUsageByLabel {
                    label: *label,
                    records: 0,
                    input_tokens: None,
                    output_tokens: None,
                    reasoning_tokens: None,
                    cache_read_tokens: None,
                    cache_write_tokens: None,
                    uncached_tokens: None,
                })
                .collect(),
            cache_observations: TELEMETRY_CACHE_LABELS
                .iter()
                .map(|label| CacheUsageByLabel {
                    label: *label,
                    records: 0,
                    cache_read_tokens: None,
                    cache_write_tokens: None,
                    uncached_input_tokens: None,
                    estimated_input_tokens: None,
                })
                .collect(),
            cache_hit_rate_percent: LabelledCount::unknown(),
            requested_effort: LabelledText::unknown(),
            effective_effort: LabelledText::unknown(),
            cost: CostUsageReport {
                buckets: Vec::new(),
                records_by_label: TELEMETRY_LABEL_ORDER
                    .iter()
                    .map(|label| LabelRecordCount {
                        label: *label,
                        records: 0,
                    })
                    .collect(),
            },
            task_outcome: LabelledText::unknown(),
            attempts: LabelledCount::calculated(1),
            retries: LabelledCount::calculated(0),
            restarts: LabelledCount::calculated(0),
            tool_calls: LabelledCount::calculated(0),
            errors: LabelledCount::calculated(0),
            timeouts: LabelledCount::calculated(0),
            compressions: LabelledCount::calculated(0),
            compression_signals: LabelledCount::calculated(0),
            checkpoints: LabelledCount::calculated(0),
            rotations: LabelledCount::calculated(0),
            failovers: LabelledCount::calculated(0),
            confirmed_effects: LabelledCount::calculated(0),
            rejected_effects: LabelledCount::calculated(0),
            uncertain_effects: LabelledCount::calculated(0),
            subagent_spans: LabelledCount::calculated(0),
            subagent_open: LabelledCount::calculated(0),
            subagent_aggregate_seconds: LabelledCount::unknown(),
            subagent_parallel_seconds: LabelledCount::unknown(),
            missing_evidence: TELEMETRY_MISSING_EVIDENCE_FLAGS
                .iter()
                .map(|flag| MissingEvidenceRow {
                    flag: (*flag).to_string(),
                    count: LabelledCount::calculated(0),
                })
                .collect(),
            retry_reconciliation: RetryReconciliation {
                attempts: LabelledCount::calculated(1),
                initial_attempts: LabelledCount::calculated(1),
                retry_attempts: LabelledCount::calculated(0),
                restart_attempts: LabelledCount::calculated(0),
                handover_attempts: LabelledCount::calculated(0),
                handover_records: LabelledCount::calculated(0),
                failover_decisions: LabelledCount::calculated(0),
                failure_outcomes: LabelledCount::calculated(0),
                restart_recoveries: LabelledCount::calculated(0),
                retrying_transitions: LabelledCount::calculated(0),
            },
        }
    }

    fn minimal_trace() -> TaskTrace {
        TaskTrace {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: "project-a".to_string(),
            task_id: "task-1".to_string(),
            limit: 10,
            truncated: false,
            entries: vec![
                entry(1, TraceSource::Event, "event:1", "task_created"),
                entry(
                    2,
                    TraceSource::Attempt,
                    "attempt:1:opened",
                    "attempt_opened",
                ),
            ],
        }
    }

    #[test]
    fn labelled_values_never_collapse_unknown_into_zero() {
        assert_eq!(
            LabelledCount::calculated(0).label,
            TelemetryLabel::Calculated
        );
        assert_eq!(LabelledCount::calculated(0).value, Some(0));
        assert_eq!(LabelledCount::unknown().label, TelemetryLabel::Unknown);
        assert_eq!(LabelledCount::unknown().value, None);
        assert!(LabelledCount::unknown().validate().is_ok());
        let bad = LabelledCount {
            label: TelemetryLabel::Unknown,
            value: Some(0),
        };
        assert_eq!(bad.validate(), Err("telemetry_report"));
        let missing = LabelledCount {
            label: TelemetryLabel::Measured,
            value: None,
        };
        assert_eq!(missing.validate(), Err("telemetry_report"));
        assert!(LabelledText::unknown().validate().is_ok());
        assert!(LabelledText::measured("medium").validate().is_ok());
        let bad_text = LabelledText {
            label: TelemetryLabel::Measured,
            value: Some("bad token!".to_string()),
        };
        assert_eq!(bad_text.validate(), Err("telemetry_report"));
    }

    #[test]
    fn phases_map_from_task_status_and_cover_every_status() {
        assert_eq!(trace_phase_for_status(TaskStatus::Draft), TracePhase::Queue);
        assert_eq!(
            trace_phase_for_status(TaskStatus::Queued),
            TracePhase::Queue
        );
        assert_eq!(
            trace_phase_for_status(TaskStatus::Planning),
            TracePhase::Planning
        );
        assert_eq!(
            trace_phase_for_status(TaskStatus::Running),
            TracePhase::Execution
        );
        assert_eq!(
            trace_phase_for_status(TaskStatus::Verifying),
            TracePhase::Verification
        );
        for status in [
            TaskStatus::Waiting,
            TaskStatus::WaitingForApproval,
            TaskStatus::WaitingForQuota,
            TaskStatus::Paused,
            TaskStatus::Blocked,
            TaskStatus::Retrying,
        ] {
            assert_eq!(trace_phase_for_status(status), TracePhase::Waiting);
            assert!(is_waiting_status(status));
        }
        assert_eq!(
            trace_phase_for_status(TaskStatus::Reconciling),
            TracePhase::Recovery
        );
        assert_eq!(
            trace_phase_for_status(TaskStatus::Stopped),
            TracePhase::Stopped
        );
        for status in [
            TaskStatus::Completed,
            TaskStatus::Failed,
            TaskStatus::Cancelled,
        ] {
            assert_eq!(trace_phase_for_status(status), TracePhase::Terminal);
            assert!(!is_waiting_status(status));
        }
    }

    #[test]
    fn trace_and_report_validation_accept_the_minimal_shapes() {
        let trace = minimal_trace();
        assert_eq!(validate_task_trace(&trace), Ok(()));
        let report = minimal_report();
        assert_eq!(validate_usage_report(&report), Ok(()));
        let export = TelemetryExport {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            export_format: TelemetryExportFormat::Json,
            project_id: "project-a".to_string(),
            task_id: "task-1".to_string(),
            trace,
            usage_report: report,
        };
        assert_eq!(validate_telemetry_export(&export), Ok(()));
        let json = serde_json::to_string(&export).expect("serialize export");
        assert!(!json.contains("prompt"));
        assert!(!json.contains("reasoning_content"));
        let round_trip: TelemetryExport = serde_json::from_str(&json).expect("parse export");
        assert_eq!(round_trip, export);
    }

    #[test]
    fn trace_validation_fails_closed_on_breaks() {
        let mut trace = minimal_trace();
        trace.entries[1].ordinal = 3;
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));

        let mut trace = minimal_trace();
        trace.entries[1].kind = "attempt_opened_extra".to_string();
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));

        let mut trace = minimal_trace();
        trace.entries[0].correlation.request = Some("req-1".to_string());
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));

        let mut trace = minimal_trace();
        trace.entries[0].correlation.workflow = Some("workflow-1".to_string());
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));

        let mut trace = minimal_trace();
        trace.entries[0].state_version = None;
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));

        let mut trace = minimal_trace();
        trace.entries[0].label = TelemetryLabel::Unknown;
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));

        let mut trace = minimal_trace();
        trace.entries[1].correlation.project_id = "project-b".to_string();
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));

        let mut trace = minimal_trace();
        trace.truncated = true;
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));

        let mut trace = minimal_trace();
        trace.entries[1].source_ref = trace.entries[0].source_ref.clone();
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));

        let mut trace = minimal_trace();
        trace.limit = 0;
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));

        let mut trace = minimal_trace();
        trace.contract_version = TELEMETRY_CONTRACT_VERSION + 1;
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));
    }

    #[test]
    fn report_validation_fails_closed_on_label_and_shape_breaks() {
        let mut report = minimal_report();
        report.elapsed_seconds = LabelledCount {
            label: TelemetryLabel::Measured,
            value: Some(10),
        };
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));

        let mut report = minimal_report();
        report.waiting_by_reason[0].seconds = LabelledCount::unknown();
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));

        let mut report = minimal_report();
        report.waiting_by_reason[0].reason = "other".to_string();
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));

        let mut report = minimal_report();
        report.waiting_seconds = LabelledCount::calculated(5);
        report.waiting_by_reason[0].seconds = LabelledCount::calculated(4);
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));

        let mut report = minimal_report();
        report.token_totals[4].input_tokens = Some(0);
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));

        let mut report = minimal_report();
        report.token_totals[1].records = 1;
        report.token_totals[1].input_tokens = Some(10);
        report.token_totals[1].cache_read_tokens = Some(11);
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));

        let mut report = minimal_report();
        report.cache_observations[1].estimated_input_tokens = Some(10);
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));

        let mut report = minimal_report();
        report.cache_hit_rate_percent = LabelledCount::calculated(50);
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));

        let mut report = minimal_report();
        report.requested_effort = LabelledText::measured("medium");
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));

        let mut report = minimal_report();
        report.effective_effort = LabelledText::measured("medium");
        assert_eq!(validate_usage_report(&report), Ok(()));

        let mut report = minimal_report();
        report.task_outcome = LabelledText::measured("running");
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));
        let mut report = minimal_report();
        report.task_outcome = LabelledText::measured("completed");
        assert_eq!(validate_usage_report(&report), Ok(()));

        let mut report = minimal_report();
        report.attempts = LabelledCount::unknown();
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));

        let mut report = minimal_report();
        report.subagent_aggregate_seconds = LabelledCount::calculated(0);
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));
    }

    #[test]
    fn cost_buckets_separate_currency_snapshot_and_label() {
        let mut report = minimal_report();
        report.cost.buckets = vec![
            CostUsageBucket {
                currency: "EUR".to_string(),
                pricing_snapshot_version: "pricing-2026-12".to_string(),
                label: TelemetryLabel::ProviderReported,
                records: 1,
                cost_micros: 100,
            },
            CostUsageBucket {
                currency: "EUR".to_string(),
                pricing_snapshot_version: "pricing-2027-01".to_string(),
                label: TelemetryLabel::Calculated,
                records: 1,
                cost_micros: 50,
            },
        ];
        report.cost.records_by_label[1].records = 1;
        report.cost.records_by_label[2].records = 1;
        assert_eq!(validate_usage_report(&report), Ok(()));

        // Unknown cost label never produces a bucket.
        let mut bad = report.clone();
        bad.cost.buckets[1].label = TelemetryLabel::Unknown;
        bad.cost.records_by_label[2].records = 0;
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));

        // Buckets must be sorted and unique.
        let mut bad = report.clone();
        bad.cost.buckets.swap(0, 1);
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));

        // Bucket record counts must match the per-label counts.
        let mut bad = report.clone();
        bad.cost.buckets[0].records = 2;
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));

        // Missing currency or pricing snapshot version is refused.
        let mut bad = report.clone();
        bad.cost.buckets[0].currency = "eur".to_string();
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));
        let mut bad = report;
        bad.cost.buckets[0].pricing_snapshot_version = String::new();
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));
    }

    #[test]
    fn serde_shapes_refuse_extra_and_missing_keys() {
        let report = minimal_report();
        let mut value = serde_json::to_value(&report).expect("value");
        value["prompt"] = serde_json::json!("raw prompt");
        assert!(serde_json::from_value::<UsageReport>(value).is_err());

        let mut value = serde_json::to_value(&report).expect("value");
        value
            .as_object_mut()
            .expect("object")
            .remove("elapsed_seconds");
        assert!(serde_json::from_value::<UsageReport>(value).is_err());

        let mut value = serde_json::to_value(&report).expect("value");
        value["elapsed_seconds"] = serde_json::json!({"label": "unknown", "value": 0});
        let parsed: UsageReport = serde_json::from_value(value).expect("parses but invalid");
        assert_eq!(validate_usage_report(&parsed), Err("telemetry_report"));

        let trace = minimal_trace();
        let mut value = serde_json::to_value(&trace).expect("value");
        value["reasoning_content"] = serde_json::json!("hidden");
        assert!(serde_json::from_value::<TaskTrace>(value).is_err());

        // A missing `label` is refused by serde; a missing `value` parses as
        // `None` and then fails the labelled-value invariant for known labels.
        let parsed: Result<LabelledCount, _> = serde_json::from_str(r#"{"value": 1}"#);
        assert!(parsed.is_err());
        let parsed: LabelledCount =
            serde_json::from_str(r#"{"label": "measured"}"#).expect("parses without value");
        assert_eq!(parsed.validate(), Err("telemetry_report"));
    }

    fn trace_of(entries: Vec<TaskTraceEntry>) -> TaskTrace {
        TaskTrace {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: "project-a".to_string(),
            task_id: "task-1".to_string(),
            limit: 10,
            truncated: false,
            entries,
        }
    }

    #[test]
    fn trace_validation_enforces_source_refs_correlations_and_ordering() {
        // Source_ref grammar and kind/source match for every source.
        let invalid_entries = vec![
            entry(1, TraceSource::Event, "attempt:1:opened", "task_created"),
            entry(1, TraceSource::Event, "event:0", "task_created"),
            entry(1, TraceSource::Event, "event:01", "task_created"),
            entry(1, TraceSource::Event, "event:x", "task_created"),
            entry(
                1,
                TraceSource::Attempt,
                "attempt:1:opened",
                "attempt_closed",
            ),
            entry(
                1,
                TraceSource::Attempt,
                "attempt:0:opened",
                "attempt_opened",
            ),
            entry(
                1,
                TraceSource::Delegation,
                "subagent:slot-a:started",
                "subagent_finished",
            ),
            entry(
                1,
                TraceSource::Delegation,
                "subagent:slot-a:finished",
                "subagent_started",
            ),
            entry(
                1,
                TraceSource::CacheObservation,
                "cache:0",
                "cache_observation",
            ),
            entry(
                1,
                TraceSource::CacheObservation,
                "cache:x",
                "cache_observation",
            ),
            entry(1, TraceSource::StepOutcome, "step:1:0", "tool_call"),
            entry(1, TraceSource::StepOutcome, "step:0:1", "tool_call"),
            entry(1, TraceSource::StepOutcome, "step:1", "tool_call"),
        ];
        for bad in invalid_entries {
            assert_eq!(
                validate_task_trace(&trace_of(vec![bad])),
                Err("telemetry_trace")
            );
        }

        // Correlation invariants: subagent only on delegation, tool only on
        // the tool_call step kind.
        let mut trace = minimal_trace();
        trace.entries[0].correlation.subagent = Some("slot-a".to_string());
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));

        let mut trace = trace_of(vec![entry(
            1,
            TraceSource::Delegation,
            "subagent:slot-a:started",
            "subagent_started",
        )]);
        trace.entries[0].correlation.subagent = None;
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));
        let mut trace = trace_of(vec![entry(
            1,
            TraceSource::Delegation,
            "subagent:slot-a:started",
            "subagent_started",
        )]);
        trace.entries[0].correlation.attempt = None;
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));

        let mut trace = trace_of(vec![entry(
            1,
            TraceSource::StepOutcome,
            "step:1:1",
            "tool_call",
        )]);
        trace.entries[0].correlation.tool = None;
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));
        let mut trace = trace_of(vec![entry(
            1,
            TraceSource::StepOutcome,
            "step:1:1",
            "failure",
        )]);
        trace.entries[0].correlation.tool = Some("fp-1".to_string());
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));

        // Correlation attempt must match the attempt and step references.
        let mut trace = trace_of(vec![entry(
            1,
            TraceSource::Attempt,
            "attempt:1:opened",
            "attempt_opened",
        )]);
        trace.entries[0].correlation.attempt = Some(2);
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));
        let mut trace = trace_of(vec![entry(
            1,
            TraceSource::Attempt,
            "attempt:1:opened",
            "attempt_opened",
        )]);
        trace.entries[0].correlation.attempt = None;
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));
        let mut trace = trace_of(vec![entry(
            1,
            TraceSource::StepOutcome,
            "step:2:1",
            "narration",
        )]);
        trace.entries[0].correlation.attempt = Some(1);
        assert_eq!(validate_task_trace(&trace), Err("telemetry_trace"));

        // Within-source ordering: event seq ascending at equal timestamps.
        let mut event_two = entry(1, TraceSource::Event, "event:2", "task_created");
        let mut event_one = entry(2, TraceSource::Event, "event:1", "checkpoint_saved");
        event_two.recorded_at = 100;
        event_one.recorded_at = 100;
        assert_eq!(
            validate_task_trace(&trace_of(vec![event_two.clone(), event_one.clone()])),
            Err("telemetry_trace")
        );
        event_one.recorded_at = 99;
        assert_eq!(
            validate_task_trace(&trace_of(vec![event_two, event_one])),
            Err("telemetry_trace")
        );

        // Attempts: attempt number ascending, opened before closed.
        let mut attempt_two = entry(
            1,
            TraceSource::Attempt,
            "attempt:2:opened",
            "attempt_opened",
        );
        let mut attempt_one = entry(
            2,
            TraceSource::Attempt,
            "attempt:1:opened",
            "attempt_opened",
        );
        attempt_two.recorded_at = 100;
        attempt_one.recorded_at = 100;
        assert_eq!(
            validate_task_trace(&trace_of(vec![attempt_two, attempt_one])),
            Err("telemetry_trace")
        );
        let mut closed = entry(
            1,
            TraceSource::Attempt,
            "attempt:1:closed",
            "attempt_closed",
        );
        let mut opened = entry(
            2,
            TraceSource::Attempt,
            "attempt:1:opened",
            "attempt_opened",
        );
        closed.recorded_at = 100;
        opened.recorded_at = 100;
        assert_eq!(
            validate_task_trace(&trace_of(vec![closed, opened])),
            Err("telemetry_trace")
        );
        let mut opened = entry(
            1,
            TraceSource::Attempt,
            "attempt:1:opened",
            "attempt_opened",
        );
        let mut closed = entry(
            2,
            TraceSource::Attempt,
            "attempt:1:closed",
            "attempt_closed",
        );
        opened.recorded_at = 100;
        closed.recorded_at = 100;
        assert_eq!(validate_task_trace(&trace_of(vec![opened, closed])), Ok(()));

        // Delegations: started before finished, then slot order.
        let mut finished = entry(
            1,
            TraceSource::Delegation,
            "subagent:slot-a:finished",
            "subagent_finished",
        );
        let mut started = entry(
            2,
            TraceSource::Delegation,
            "subagent:slot-a:started",
            "subagent_started",
        );
        finished.recorded_at = 100;
        started.recorded_at = 100;
        assert_eq!(
            validate_task_trace(&trace_of(vec![finished, started])),
            Err("telemetry_trace")
        );
        let mut slot_b = entry(
            1,
            TraceSource::Delegation,
            "subagent:slot-b:started",
            "subagent_started",
        );
        let mut slot_a = entry(
            2,
            TraceSource::Delegation,
            "subagent:slot-a:started",
            "subagent_started",
        );
        slot_b.recorded_at = 100;
        slot_a.recorded_at = 100;
        assert_eq!(
            validate_task_trace(&trace_of(vec![slot_b, slot_a])),
            Err("telemetry_trace")
        );

        // Event, attempt, delegation, observation and step seqs ascend.
        let mut obs_two = entry(
            1,
            TraceSource::CacheObservation,
            "cache:2",
            "cache_observation",
        );
        let mut obs_one = entry(
            2,
            TraceSource::CacheObservation,
            "cache:1",
            "cache_observation",
        );
        obs_two.recorded_at = 100;
        obs_one.recorded_at = 100;
        assert_eq!(
            validate_task_trace(&trace_of(vec![obs_two, obs_one])),
            Err("telemetry_trace")
        );
        let mut step_two = entry(1, TraceSource::StepOutcome, "step:1:2", "narration");
        let mut step_one = entry(2, TraceSource::StepOutcome, "step:1:1", "narration");
        step_two.recorded_at = 100;
        step_one.recorded_at = 100;
        assert_eq!(
            validate_task_trace(&trace_of(vec![step_two, step_one])),
            Err("telemetry_trace")
        );

        // Cross-source ordering uses the fixed source rank at equal timestamps.
        let mut event = entry(1, TraceSource::Event, "event:1", "task_created");
        let mut attempt = entry(
            2,
            TraceSource::Attempt,
            "attempt:1:opened",
            "attempt_opened",
        );
        event.recorded_at = 100;
        attempt.recorded_at = 100;
        assert_eq!(validate_task_trace(&trace_of(vec![event, attempt])), Ok(()));
    }

    #[test]
    fn trace_validation_accepts_the_maximum_delegation_slot_source_ref() {
        let slot = "s".repeat(MAX_TELEMETRY_DELEGATION_SLOT_CHARS);
        let mut started = entry(
            1,
            TraceSource::Delegation,
            &format!("subagent:{slot}:started"),
            "subagent_started",
        );
        let mut finished = entry(
            2,
            TraceSource::Delegation,
            &format!("subagent:{slot}:finished"),
            "subagent_finished",
        );
        assert_eq!(
            started.source_ref.chars().count(),
            MAX_TELEMETRY_SOURCE_REF_CHARS - 1
        );
        assert_eq!(
            finished.source_ref.chars().count(),
            MAX_TELEMETRY_SOURCE_REF_CHARS
        );
        started.recorded_at = 100;
        finished.recorded_at = 100;
        assert_eq!(
            validate_task_trace(&trace_of(vec![started, finished])),
            Ok(())
        );

        let long_slot = "s".repeat(MAX_TELEMETRY_DELEGATION_SLOT_CHARS + 1);
        let bad = entry(
            1,
            TraceSource::Delegation,
            &format!("subagent:{long_slot}:started"),
            "subagent_started",
        );
        assert_eq!(
            validate_task_trace(&trace_of(vec![bad])),
            Err("telemetry_trace")
        );
    }

    #[test]
    fn report_validation_enforces_cache_rate_uncached_and_subagent_labels() {
        // Wrong calculated hit rate is refused, correct one accepted.
        let mut report = minimal_report();
        report.cache_observations[0].records = 1;
        report.cache_observations[0].cache_read_tokens = Some(60);
        report.cache_observations[0].cache_write_tokens = Some(20);
        report.cache_observations[0].uncached_input_tokens = Some(20);
        report.cache_hit_rate_percent = LabelledCount::calculated(74);
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));
        report.cache_hit_rate_percent = LabelledCount::calculated(75);
        assert_eq!(validate_usage_report(&report), Ok(()));
        // Unknown is refused while the provider-reported denominator is non-zero.
        report.cache_hit_rate_percent = LabelledCount::unknown();
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));

        // A zero denominator is unknown, never a calculated zero.
        let mut report = minimal_report();
        report.cache_observations[0].records = 1;
        report.cache_observations[0].cache_read_tokens = Some(0);
        report.cache_observations[0].cache_write_tokens = Some(0);
        report.cache_observations[0].uncached_input_tokens = Some(0);
        assert_eq!(validate_usage_report(&report), Ok(()));
        report.cache_hit_rate_percent = LabelledCount::calculated(0);
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));

        // uncached_tokens equals input - cache_read when all three are present.
        let mut report = minimal_report();
        report.token_totals[1].records = 1;
        report.token_totals[1].input_tokens = Some(10);
        report.token_totals[1].cache_read_tokens = Some(3);
        report.token_totals[1].uncached_tokens = Some(8);
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));
        report.token_totals[1].uncached_tokens = Some(7);
        assert_eq!(validate_usage_report(&report), Ok(()));

        // Subagent aggregate and parallel seconds share one known/unknown label.
        let mut report = minimal_report();
        report.subagent_spans = LabelledCount::calculated(1);
        report.subagent_aggregate_seconds = LabelledCount::calculated(10);
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));
        report.subagent_parallel_seconds = LabelledCount::calculated(5);
        assert_eq!(validate_usage_report(&report), Ok(()));
        report.subagent_aggregate_seconds = LabelledCount::unknown();
        assert_eq!(validate_usage_report(&report), Err("telemetry_report"));
    }

    #[test]
    fn report_validation_enforces_missing_evidence_flags_and_retry_partition() {
        let report = minimal_report();
        assert_eq!(validate_usage_report(&report), Ok(()));

        // Fixed flag order, six calculated rows only.
        let mut bad = report.clone();
        bad.missing_evidence[0].flag = "unknown_flag".to_string();
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));
        let mut bad = report.clone();
        bad.missing_evidence.truncate(5);
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));
        let mut bad = report.clone();
        bad.missing_evidence.swap(0, 1);
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));
        let mut bad = report.clone();
        bad.missing_evidence[2].count = LabelledCount::unknown();
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));
        let mut bad = report.clone();
        bad.missing_evidence[2].count.label = TelemetryLabel::Measured;
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));

        // The partition must equal attempts and agree with the report counts.
        let mut bad = report.clone();
        bad.retry_reconciliation.initial_attempts = LabelledCount::calculated(0);
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));
        let mut bad = report.clone();
        bad.retry_reconciliation.attempts = LabelledCount::calculated(2);
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));
        let mut good = report.clone();
        good.attempts = LabelledCount::calculated(2);
        good.retries = LabelledCount::calculated(1);
        good.retry_reconciliation.attempts = LabelledCount::calculated(2);
        good.retry_reconciliation.initial_attempts = LabelledCount::calculated(1);
        good.retry_reconciliation.retry_attempts = LabelledCount::calculated(1);
        good.retry_reconciliation.failure_outcomes = LabelledCount::calculated(3);
        assert_eq!(validate_usage_report(&good), Ok(()));
        let mut bad = good.clone();
        bad.retries = LabelledCount::calculated(0);
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));
        let mut bad = good.clone();
        bad.restarts = LabelledCount::calculated(1);
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));
        let mut bad = good.clone();
        bad.retry_reconciliation.failure_outcomes = LabelledCount::unknown();
        assert_eq!(validate_usage_report(&bad), Err("telemetry_report"));
    }

    #[test]
    fn cost_buckets_allow_sums_above_the_per_record_bound() {
        let max = crate::quota::MAX_TELEMETRY_COST_MICROS;
        let mut report = minimal_report();
        report.cost.buckets = vec![CostUsageBucket {
            currency: "EUR".to_string(),
            pricing_snapshot_version: "pricing-2026-12".to_string(),
            label: TelemetryLabel::ProviderReported,
            records: 2,
            cost_micros: max * 2,
        }];
        report.cost.records_by_label[1].records = 2;
        assert_eq!(validate_usage_report(&report), Ok(()));
    }

    #[test]
    fn prune_report_validation_enforces_counts_bounds_and_floor() {
        let report = TelemetryPruneReport {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: "project-a".to_string(),
            task_id: "task-1".to_string(),
            before_unix_seconds: 100,
            max_rows: MAX_TELEMETRY_PRUNE_ROWS,
            dry_run: true,
            eligible_events: 2,
            pruned_events: 0,
            eligible_cost_evidence: 1,
            cutoff_seq: Some(8),
            retention_floor_min_seq: None,
        };
        assert_eq!(validate_telemetry_prune_report(&report), Ok(()));
        let mut confirmed = report.clone();
        confirmed.dry_run = false;
        confirmed.pruned_events = 2;
        confirmed.retention_floor_min_seq = Some(8);
        assert_eq!(validate_telemetry_prune_report(&confirmed), Ok(()));
        // A dry-run after a confirmed prune may report a persisted floor below
        // a newer cutoff because it prunes nothing.
        let mut dry_after_prune = report.clone();
        dry_after_prune.cutoff_seq = Some(12);
        dry_after_prune.retention_floor_min_seq = Some(8);
        assert_eq!(validate_telemetry_prune_report(&dry_after_prune), Ok(()));
        let mut bad = confirmed.clone();
        bad.pruned_events = 1;
        assert_eq!(
            validate_telemetry_prune_report(&bad),
            Err("telemetry_prune")
        );
        let mut bad = report.clone();
        bad.eligible_events = u64::from(MAX_TELEMETRY_PRUNE_ROWS) + 1;
        assert_eq!(
            validate_telemetry_prune_report(&bad),
            Err("telemetry_prune")
        );
        let mut bad = report.clone();
        bad.before_unix_seconds = 0;
        assert_eq!(
            validate_telemetry_prune_report(&bad),
            Err("telemetry_prune")
        );
        let mut bad = confirmed;
        bad.retention_floor_min_seq = Some(7);
        assert_eq!(
            validate_telemetry_prune_report(&bad),
            Err("telemetry_prune")
        );
        let empty = TelemetryPruneReport {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: "project-a".to_string(),
            task_id: "task-1".to_string(),
            before_unix_seconds: 100,
            max_rows: MAX_TELEMETRY_PRUNE_ROWS,
            dry_run: true,
            eligible_events: 0,
            pruned_events: 0,
            eligible_cost_evidence: 0,
            cutoff_seq: None,
            retention_floor_min_seq: None,
        };
        assert_eq!(validate_telemetry_prune_report(&empty), Ok(()));
    }

    #[test]
    fn retention_policy_validation_and_cutoff_are_fail_closed() {
        let policy = TelemetryRetentionPolicy {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: "project-a".to_string(),
            max_event_age_seconds: MAX_TELEMETRY_RETENTION_AGE_SECONDS,
            policy_version: 1,
            updated_at: 0,
        };
        assert_eq!(validate_telemetry_retention_policy(&policy), Ok(()));
        let mut bad = policy.clone();
        bad.contract_version = TELEMETRY_CONTRACT_VERSION - 1;
        assert_eq!(
            validate_telemetry_retention_policy(&bad),
            Err("telemetry_policy")
        );
        let mut bad = policy.clone();
        bad.project_id = "bad project!".to_string();
        assert_eq!(
            validate_telemetry_retention_policy(&bad),
            Err("telemetry_policy")
        );
        let mut bad = policy.clone();
        bad.project_id = String::new();
        assert_eq!(
            validate_telemetry_retention_policy(&bad),
            Err("telemetry_policy")
        );
        let mut bad = policy.clone();
        bad.max_event_age_seconds = 0;
        assert_eq!(
            validate_telemetry_retention_policy(&bad),
            Err("telemetry_policy")
        );
        let mut bad = policy.clone();
        bad.max_event_age_seconds = MAX_TELEMETRY_RETENTION_AGE_SECONDS + 1;
        assert_eq!(
            validate_telemetry_retention_policy(&bad),
            Err("telemetry_policy")
        );
        let mut bad = policy.clone();
        bad.policy_version = 0;
        assert_eq!(
            validate_telemetry_retention_policy(&bad),
            Err("telemetry_policy")
        );
        let mut bad = policy.clone();
        bad.updated_at = -1;
        assert_eq!(
            validate_telemetry_retention_policy(&bad),
            Err("telemetry_policy")
        );
        assert_eq!(MAX_TELEMETRY_RETENTION_AGE_SECONDS, 315_360_000);
        assert_eq!(telemetry_retention_cutoff(1_000, 100), Some(900));
        assert_eq!(telemetry_retention_cutoff(100, 100), None);
        assert_eq!(telemetry_retention_cutoff(99, 100), None);
        assert_eq!(telemetry_retention_cutoff(i64::MAX, 1), Some(i64::MAX - 1));
        assert_eq!(telemetry_retention_cutoff(i64::MIN, 1), None);
        assert_eq!(telemetry_retention_cutoff(100, u64::MAX), None);
    }

    #[test]
    fn retention_policy_record_serializes_exact_keys_and_rejects_unknown_fields() {
        let policy = TelemetryRetentionPolicy {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: "project-a".to_string(),
            max_event_age_seconds: 60,
            policy_version: 2,
            updated_at: 10,
        };
        let value = serde_json::to_value(&policy).expect("policy json");
        let mut keys: Vec<&str> = value
            .as_object()
            .expect("policy object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort();
        assert_eq!(
            keys,
            vec![
                "contract_version",
                "max_event_age_seconds",
                "policy_version",
                "project_id",
                "updated_at",
            ]
        );
        let extra = serde_json::json!({
            "contract_version": TELEMETRY_CONTRACT_VERSION,
            "project_id": "project-a",
            "max_event_age_seconds": 60,
            "policy_version": 2,
            "updated_at": 10,
            "extra": true,
        });
        assert!(serde_json::from_value::<TelemetryRetentionPolicy>(extra).is_err());
        let missing = serde_json::json!({
            "contract_version": TELEMETRY_CONTRACT_VERSION,
            "project_id": "project-a",
            "max_event_age_seconds": 60,
            "policy_version": 2,
        });
        assert!(serde_json::from_value::<TelemetryRetentionPolicy>(missing).is_err());
    }

    fn analytics_model() -> AnalyticsReadModel {
        AnalyticsReadModel {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: "project-a".into(),
            captured_at: 30,
            window: AnalyticsWindow {
                start_at: 10,
                end_at: 20,
            },
            comparison: None,
            filters: Vec::new(),
            categories: ANALYTICS_CATEGORY_ORDER
                .iter()
                .map(|category| AnalyticsCategoryRow {
                    category: *category,
                    metrics: Vec::new(),
                    breakdown: Vec::new(),
                    truncated: false,
                })
                .collect(),
        }
    }

    fn status_filter(value: &str) -> AnalyticsFilter {
        AnalyticsFilter {
            dimension: AnalyticsFilterDimension::TaskStatus,
            value: value.into(),
        }
    }

    #[test]
    fn analytics_scope_rules_are_fail_closed() {
        assert_eq!(analytics_model().validate(), Ok(()));
        let refused = |change: &dyn Fn(&mut AnalyticsReadModel)| {
            let mut model = analytics_model();
            change(&mut model);
            model.validate().expect_err("refusal")
        };
        for label in [
            refused(&|m| m.project_id = "global".into()),
            refused(&|m| m.window.start_at = 20),
            refused(&|m| m.window.start_at = -1),
            refused(&|m| m.captured_at = 19),
            refused(&|m| {
                m.comparison = Some(AnalyticsWindow {
                    start_at: 0,
                    end_at: 11,
                })
            }),
            refused(&|m| m.filters = vec![status_filter("running"), status_filter("failed")]),
            refused(&|m| m.filters = vec![status_filter("failed"), status_filter("failed")]),
            refused(&|m| m.filters = vec![status_filter("bad value")]),
            refused(&|m| m.filters = (0..9).map(|i| status_filter(&format!("v{i}"))).collect()),
            refused(&|m| m.contract_version = 3),
            refused(&|m| m.categories.swap(0, 1)),
            refused(&|m| {
                m.categories.pop();
            }),
        ] {
            assert_eq!(label, "telemetry_analytics");
        }
        for filter in [
            status_filter("nonsense"),
            AnalyticsFilter {
                dimension: AnalyticsFilterDimension::Agent,
                value: "openai".into(),
            },
            AnalyticsFilter {
                dimension: AnalyticsFilterDimension::Tool,
                value: "openai".into(),
            },
            AnalyticsFilter {
                dimension: AnalyticsFilterDimension::Extension,
                value: "openai".into(),
            },
            AnalyticsFilter {
                dimension: AnalyticsFilterDimension::Provider,
                value: "vendor/provider".into(),
            },
            AnalyticsFilter {
                dimension: AnalyticsFilterDimension::Model,
                value: "@model".into(),
            },
            AnalyticsFilter {
                dimension: AnalyticsFilterDimension::Task,
                value: "task/one".into(),
            },
        ] {
            assert_eq!(
                refused(&|m| m.filters = vec![filter.clone()]),
                "telemetry_analytics_filter"
            );
        }
        for filter in [
            AnalyticsFilter {
                dimension: AnalyticsFilterDimension::Provider,
                value: "fixture-provider".into(),
            },
            AnalyticsFilter {
                dimension: AnalyticsFilterDimension::Model,
                value: "fixture-model:1".into(),
            },
            AnalyticsFilter {
                dimension: AnalyticsFilterDimension::Task,
                value: "task-one".into(),
            },
            status_filter("completed"),
        ] {
            let mut model = analytics_model();
            model.filters = vec![filter];
            assert_eq!(model.validate(), Ok(()));
        }
        let mut ordered = analytics_model();
        ordered.filters = vec![
            AnalyticsFilter {
                dimension: AnalyticsFilterDimension::Provider,
                value: "fixture-provider".into(),
            },
            AnalyticsFilter {
                dimension: AnalyticsFilterDimension::Model,
                value: "fixture-model".into(),
            },
            status_filter("completed"),
            AnalyticsFilter {
                dimension: AnalyticsFilterDimension::Task,
                value: "task-one".into(),
            },
        ];
        assert_eq!(ordered.validate(), Ok(()));
        for direction in [
            "provider",
            "model",
            "agent",
            "tool",
            "extension",
            "task_status",
            "task",
        ] {
            let dimension: AnalyticsFilterDimension = direction.parse().expect("dimension");
            assert_eq!(dimension.as_str(), direction);
        }
        assert_eq!(
            "bogus".parse::<AnalyticsFilterDimension>(),
            Err("telemetry_analytics_filter")
        );
    }

    #[test]
    fn analytics_metric_label_and_breakdown_rules_are_fail_closed() {
        for (index, metric) in ANALYTICS_METRIC_ORDER.iter().enumerate() {
            assert_eq!(*metric as usize, index);
            assert_eq!(
                serde_json::to_value(metric).expect("metric"),
                serde_json::json!(metric.as_str())
            );
        }
        let metric = AnalyticsMetric {
            id: AnalyticsMetricId::InputTokens,
            unit: AnalyticsUnit::Tokens,
            totals: vec![LabelledCount::calculated(0), LabelledCount::unknown()],
            comparison: Vec::new(),
        };
        let with = |metric: AnalyticsMetric| {
            let mut model = analytics_model();
            model.categories[0].metrics = vec![metric];
            model.validate()
        };
        assert_eq!(with(metric.clone()), Ok(()));
        let mut bad = vec![metric.clone(); 5];
        bad[0].unit = AnalyticsUnit::Count;
        bad[1].totals.reverse();
        bad[2].totals = vec![LabelledCount {
            label: TelemetryLabel::Unknown,
            value: Some(0),
        }];
        bad[3].comparison = vec![LabelledCount::calculated(1)];
        bad[4].totals = Vec::new();
        for metric in bad {
            assert_eq!(with(metric), Err("telemetry_analytics"));
        }

        let rows = |count: usize, truncated: bool| {
            let mut model = analytics_model();
            model.categories[1].breakdown = (0..count)
                .map(|index| AnalyticsBreakdownRow {
                    key: format!("k{index:02}"),
                    label: TelemetryLabel::Calculated,
                    value: Some(1),
                })
                .collect();
            model.categories[1].truncated = truncated;
            model.validate()
        };
        assert_eq!(rows(16, true), Ok(()));
        assert_eq!(rows(15, false), Ok(()));
        assert_eq!(rows(16, false), Err("telemetry_analytics"));
        assert_eq!(rows(17, true), Err("telemetry_analytics"));

        let mut value = serde_json::to_value(analytics_model()).expect("json");
        value["prompt"] = serde_json::json!("content");
        assert!(serde_json::from_value::<AnalyticsReadModel>(value).is_err());
    }
    #[test]
    fn non_event_prune_schedule_and_tick_reports_validate_fail_closed() {
        let rows = TELEMETRY_NON_EVENT_PRUNE_TABLES
            .iter()
            .map(|table| NonEventPruneTableRow {
                table: (*table).to_string(),
                eligible: if *table == "task_attempts" { 2 } else { 0 },
                pruned: 0,
            })
            .collect::<Vec<_>>();
        let dry = TelemetryNonEventPruneReport {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: "project-a".to_string(),
            task_id: "task-a".to_string(),
            before_unix_seconds: 100,
            max_rows: MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
            dry_run: true,
            eligible_rows: 2,
            pruned_rows: 0,
            tables: rows.clone(),
        };
        assert_eq!(validate_telemetry_non_event_prune_report(&dry), Ok(()));
        let mut confirmed = dry.clone();
        confirmed.dry_run = false;
        confirmed.pruned_rows = 2;
        confirmed.tables[0].pruned = 2;
        assert_eq!(
            validate_telemetry_non_event_prune_report(&confirmed),
            Ok(())
        );
        let mut bad = dry.clone();
        bad.pruned_rows = 1;
        assert_eq!(
            validate_telemetry_non_event_prune_report(&bad),
            Err("telemetry_prune")
        );
        let mut bad = dry.clone();
        bad.eligible_rows = 3;
        assert_eq!(
            validate_telemetry_non_event_prune_report(&bad),
            Err("telemetry_prune")
        );
        let mut bad = dry.clone();
        bad.tables.swap(0, 1);
        assert_eq!(
            validate_telemetry_non_event_prune_report(&bad),
            Err("telemetry_prune")
        );
        let mut bad = dry.clone();
        bad.eligible_rows = u64::from(MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS) + 1;
        bad.tables[0].eligible = bad.eligible_rows;
        assert_eq!(
            validate_telemetry_non_event_prune_report(&bad),
            Err("telemetry_prune")
        );
        let mut bad = dry.clone();
        bad.before_unix_seconds = 0;
        assert_eq!(
            validate_telemetry_non_event_prune_report(&bad),
            Err("telemetry_prune")
        );

        let schedule = TelemetryRetentionSchedule {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: "project-a".to_string(),
            task_id: "task-a".to_string(),
            max_age_seconds: 100,
            interval_seconds: 60,
            next_due_at: 160,
            last_tick_at: Some(100),
            tick_count: 1,
            schedule_version: 1,
            updated_at: 100,
        };
        assert_eq!(validate_telemetry_retention_schedule(&schedule), Ok(()));
        let mut bad = schedule.clone();
        bad.next_due_at = 161;
        assert_eq!(
            validate_telemetry_retention_schedule(&bad),
            Err("telemetry_schedule")
        );
        let mut bad = schedule.clone();
        bad.last_tick_at = None;
        assert_eq!(
            validate_telemetry_retention_schedule(&bad),
            Err("telemetry_schedule")
        );
        let mut bad = schedule.clone();
        bad.last_tick_at = Some(101);
        assert_eq!(
            validate_telemetry_retention_schedule(&bad),
            Err("telemetry_schedule")
        );
        let mut bad = schedule.clone();
        bad.interval_seconds = 0;
        assert_eq!(
            validate_telemetry_retention_schedule(&bad),
            Err("telemetry_schedule")
        );
        let mut bad = schedule.clone();
        bad.interval_seconds = MAX_TELEMETRY_RETENTION_AGE_SECONDS + 1;
        bad.next_due_at = bad.updated_at + bad.interval_seconds;
        assert_eq!(
            validate_telemetry_retention_schedule(&bad),
            Err("telemetry_schedule")
        );
        let mut bad = schedule.clone();
        bad.schedule_version = 0;
        assert_eq!(
            validate_telemetry_retention_schedule(&bad),
            Err("telemetry_schedule")
        );

        let disabled = TelemetryScheduleTickReport {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: "project-a".to_string(),
            task_id: "task-a".to_string(),
            now_unix_seconds: 100,
            status: ScheduleTickStatus::Disabled,
            eligible_rows: 0,
            pruned_rows: 0,
            next_due_at: None,
            tick_count: None,
        };
        assert_eq!(validate_telemetry_schedule_tick_report(&disabled), Ok(()));
        let mut bad = disabled.clone();
        bad.status = ScheduleTickStatus::NotDue;
        assert_eq!(
            validate_telemetry_schedule_tick_report(&bad),
            Err("telemetry_schedule")
        );
        let ticked = TelemetryScheduleTickReport {
            status: ScheduleTickStatus::Ticked,
            eligible_rows: 3,
            pruned_rows: 3,
            next_due_at: Some(160),
            tick_count: Some(1),
            ..disabled.clone()
        };
        assert_eq!(validate_telemetry_schedule_tick_report(&ticked), Ok(()));
        let mut bad = ticked.clone();
        bad.pruned_rows = 2;
        assert_eq!(
            validate_telemetry_schedule_tick_report(&bad),
            Err("telemetry_schedule")
        );
        let mut bad = ticked.clone();
        bad.tick_count = Some(0);
        assert_eq!(
            validate_telemetry_schedule_tick_report(&bad),
            Err("telemetry_schedule")
        );
        let not_due = TelemetryScheduleTickReport {
            status: ScheduleTickStatus::NotDue,
            eligible_rows: 0,
            pruned_rows: 0,
            next_due_at: Some(160),
            tick_count: Some(0),
            ..disabled.clone()
        };
        assert_eq!(validate_telemetry_schedule_tick_report(&not_due), Ok(()));
    }
}
