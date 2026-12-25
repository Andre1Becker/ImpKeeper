//! WP10 telemetry contract 3: derived linked task trace, labelled usage report,
//! redacted export, bounded retention/deletion records and configurable
//! per-project retention policy records over the existing event ledger and
//! boundary telemetry (Round 10 Q190). Pure value types and fail-closed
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

fn label_rank(label: TelemetryLabel) -> usize {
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
    fn validate(&self) -> Result<(), &'static str> {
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
}

fn validate_summary_count(count: &LabelledCount) -> Result<u64, &'static str> {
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
}
