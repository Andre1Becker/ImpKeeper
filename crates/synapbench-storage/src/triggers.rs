//! Durable explicit triggers and scheduling: definitions that never activate
//! implicitly, deterministic due-slot evaluation under an injected clock
//! (time zones, daylight-saving transitions, missed-run policy), append-only
//! firing history, dry-run planning and bounded per-definition budgets.

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::{AmbiguousOffset, TimeZone};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use synapbench_core::clock::Clock;
use synapbench_core::event::EventType;
use synapbench_core::redaction::PayloadRedactor;

use crate::db::{Database, attempt_key, insert_event_tx};
use crate::error::StorageError;
use crate::orchestrator::table_exists;

pub const MAX_TRIGGER_ID_CHARS: usize = 64;
pub const MAX_TRIGGER_TIMEZONE_CHARS: usize = 64;
pub const MAX_TRIGGER_TEMPLATE_CHARS: usize = 256;
pub const MAX_TRIGGER_ACTOR_CHARS: usize = 128;
pub const MIN_TRIGGER_INTERVAL_SECONDS: i64 = 60;
pub const MAX_TRIGGER_INTERVAL_SECONDS: i64 = 366 * 24 * 3600;
pub const MAX_TRIGGER_DEADLINE_SECONDS: i64 = 366 * 24 * 3600;
pub const MAX_TRIGGER_BUDGET_TOKENS: i64 = 1_000_000_000_000;
pub const MAX_TRIGGER_HISTORY: usize = 64;
pub const MAX_TRIGGER_SCAN_DAYS: usize = 512;

const TRIGGER_SCHEMA_REASON: &str = "triggers_scheduler_schema";

/// Deterministic task identifier created for a fired slot; length-prefixed
/// project id and slot keep distinct project/trigger pairs from colliding on
/// the global task primary key.
pub fn trigger_task_id(project_id: &str, trigger_id: &str, scheduled_slot: i64) -> String {
    format!(
        "trigger:{}:{}:{}:{}",
        project_id.len(),
        project_id,
        trigger_id,
        scheduled_slot
    )
}

pub(crate) fn require_trigger_schema(conn: &Connection) -> Result<(), StorageError> {
    for table in ["trigger_definitions", "trigger_firings"] {
        if !table_exists(conn, table)? {
            return Err(StorageError::InvalidInput(TRIGGER_SCHEMA_REASON.into()));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerKind {
    OneTime,
    Interval,
    Recurring,
}

impl TriggerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OneTime => "one_time",
            Self::Interval => "interval",
            Self::Recurring => "recurring",
        }
    }

    fn parse(value: &str) -> Result<Self, StorageError> {
        match value {
            "one_time" => Ok(Self::OneTime),
            "interval" => Ok(Self::Interval),
            "recurring" => Ok(Self::Recurring),
            _ => Err(StorageError::InvalidStoredValue("trigger kind".into())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissedPolicy {
    Skip,
    CoalesceOne,
}

impl MissedPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Skip => "skip",
            Self::CoalesceOne => "coalesce_one",
        }
    }

    fn parse(value: &str) -> Result<Self, StorageError> {
        match value {
            "skip" => Ok(Self::Skip),
            "coalesce_one" => Ok(Self::CoalesceOne),
            _ => Err(StorageError::InvalidStoredValue("missed policy".into())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerState {
    Disabled,
    Enabled,
    Cancelled,
}

impl TriggerState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Enabled => "enabled",
            Self::Cancelled => "cancelled",
        }
    }

    fn parse(value: &str) -> Result<Self, StorageError> {
        match value {
            "disabled" => Ok(Self::Disabled),
            "enabled" => Ok(Self::Enabled),
            "cancelled" => Ok(Self::Cancelled),
            _ => Err(StorageError::InvalidStoredValue("trigger state".into())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerOutcome {
    Fired,
    FiredCoalesced,
    SkippedMissed,
    SkippedOutsideWindow,
    SkippedDeadlinePassed,
    SkippedNonexistentTime,
    RefusedBudget,
}

impl TriggerOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fired => "fired",
            Self::FiredCoalesced => "fired_coalesced",
            Self::SkippedMissed => "skipped_missed",
            Self::SkippedOutsideWindow => "skipped_outside_window",
            Self::SkippedDeadlinePassed => "skipped_deadline_passed",
            Self::SkippedNonexistentTime => "skipped_nonexistent_time",
            Self::RefusedBudget => "refused_budget",
        }
    }

    fn parse(value: &str) -> Result<Self, StorageError> {
        match value {
            "fired" => Ok(Self::Fired),
            "fired_coalesced" => Ok(Self::FiredCoalesced),
            "skipped_missed" => Ok(Self::SkippedMissed),
            "skipped_outside_window" => Ok(Self::SkippedOutsideWindow),
            "skipped_deadline_passed" => Ok(Self::SkippedDeadlinePassed),
            "skipped_nonexistent_time" => Ok(Self::SkippedNonexistentTime),
            "refused_budget" => Ok(Self::RefusedBudget),
            _ => Err(StorageError::InvalidStoredValue("trigger outcome".into())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerDefinition {
    pub project_id: String,
    pub trigger_id: String,
    pub kind: TriggerKind,
    pub timezone: String,
    pub local_date: Option<String>,
    pub local_time: Option<String>,
    pub interval_seconds: Option<i64>,
    pub anchor_at: Option<i64>,
    pub window_start: Option<i64>,
    pub window_end: Option<i64>,
    pub missed_policy: MissedPolicy,
    pub template: String,
    pub budget_tokens: Option<i64>,
    pub tokens_per_firing: Option<i64>,
    pub deadline_seconds: Option<i64>,
    pub state: TriggerState,
    pub last_slot: Option<i64>,
    pub version: u32,
    pub actor: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub effective_from: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerFiring {
    pub project_id: String,
    pub trigger_id: String,
    pub scheduled_slot: i64,
    pub outcome: TriggerOutcome,
    pub task_id: Option<String>,
    pub debit_tokens: i64,
    pub recorded_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerPlanOutcome {
    Disabled,
    Cancelled,
    NoDue,
    WouldFire,
    WouldFireCoalesced,
    WouldSkipMissed,
    WouldSkipOutsideWindow,
    WouldSkipDeadlinePassed,
    WouldSkipNonexistentTime,
    WouldRefuseBudget,
}

impl TriggerPlanOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Cancelled => "cancelled",
            Self::NoDue => "no_due",
            Self::WouldFire => "would_fire",
            Self::WouldFireCoalesced => "would_fire_coalesced",
            Self::WouldSkipMissed => "would_skip_missed",
            Self::WouldSkipOutsideWindow => "would_skip_outside_window",
            Self::WouldSkipDeadlinePassed => "would_skip_deadline_passed",
            Self::WouldSkipNonexistentTime => "would_skip_nonexistent_time",
            Self::WouldRefuseBudget => "would_refuse_budget",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerPlan {
    pub project_id: String,
    pub trigger_id: String,
    pub state: TriggerState,
    pub outcome: TriggerPlanOutcome,
    pub scheduled_slot: Option<i64>,
    pub due_slots: u32,
}

pub struct TriggerDraft<'a> {
    pub trigger_id: &'a str,
    pub kind: TriggerKind,
    pub timezone: &'a str,
    pub local_date: Option<&'a str>,
    pub local_time: Option<&'a str>,
    pub interval_seconds: Option<i64>,
    pub window_start: Option<i64>,
    pub window_end: Option<i64>,
    pub missed_policy: MissedPolicy,
    pub template: &'a str,
    pub budget_tokens: Option<i64>,
    pub tokens_per_firing: Option<i64>,
    pub deadline_seconds: Option<i64>,
}

pub struct TriggerControl<'a> {
    pub project_id: &'a str,
    pub trigger_id: &'a str,
    pub expected_version: u32,
    pub actor: &'a str,
}

pub struct TriggerUpdateRequest<'a> {
    pub project_id: &'a str,
    pub trigger_id: &'a str,
    pub expected_version: u32,
    pub actor: &'a str,
}

struct ValidatedDraft {
    trigger_id: String,
    kind: TriggerKind,
    timezone: String,
    local_date: Option<String>,
    local_time: Option<String>,
    interval_seconds: Option<i64>,
    window_start: Option<i64>,
    window_end: Option<i64>,
    missed_policy: MissedPolicy,
    template: String,
    budget_tokens: Option<i64>,
    tokens_per_firing: Option<i64>,
    deadline_seconds: Option<i64>,
}

fn is_token(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_chars
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

fn validate_template(value: &str) -> Result<(), StorageError> {
    if value.is_empty()
        || value.chars().count() > MAX_TRIGGER_TEMPLATE_CHARS
        || value.chars().any(char::is_control)
    {
        return Err(StorageError::Trigger("trigger_template"));
    }
    Ok(())
}

fn parse_local_date(value: &str) -> Result<Date, StorageError> {
    if value.len() != 10
        || value.as_bytes()[4] != b'-'
        || value.as_bytes()[7] != b'-'
        || ![0, 1, 2, 3, 5, 6, 8, 9]
            .iter()
            .all(|index| value.as_bytes()[*index].is_ascii_digit())
    {
        return Err(StorageError::Trigger("trigger_local_date"));
    }
    let (year, month, day) = (
        value[0..4]
            .parse::<i16>()
            .map_err(|_| StorageError::Trigger("trigger_local_date"))?,
        value[5..7]
            .parse::<i8>()
            .map_err(|_| StorageError::Trigger("trigger_local_date"))?,
        value[8..10]
            .parse::<i8>()
            .map_err(|_| StorageError::Trigger("trigger_local_date"))?,
    );
    Date::new(year, month, day).map_err(|_| StorageError::Trigger("trigger_local_date"))
}

fn parse_local_time(value: &str) -> Result<(i8, i8), StorageError> {
    if value.len() != 5
        || value.as_bytes()[2] != b':'
        || ![0, 1, 3, 4]
            .iter()
            .all(|index| value.as_bytes()[*index].is_ascii_digit())
    {
        return Err(StorageError::Trigger("trigger_local_time"));
    }
    let hour = value[0..2]
        .parse::<i8>()
        .map_err(|_| StorageError::Trigger("trigger_local_time"))?;
    let minute = value[3..5]
        .parse::<i8>()
        .map_err(|_| StorageError::Trigger("trigger_local_time"))?;
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) {
        return Err(StorageError::Trigger("trigger_local_time"));
    }
    Ok((hour, minute))
}

fn validate_draft(
    draft: &TriggerDraft<'_>,
    redactor: &dyn PayloadRedactor,
) -> Result<ValidatedDraft, StorageError> {
    if !is_token(draft.trigger_id, MAX_TRIGGER_ID_CHARS) {
        return Err(StorageError::Trigger("trigger_id"));
    }
    if draft.timezone.is_empty() || draft.timezone.len() > MAX_TRIGGER_TIMEZONE_CHARS {
        return Err(StorageError::Trigger("trigger_timezone"));
    }
    let zone =
        TimeZone::get(draft.timezone).map_err(|_| StorageError::Trigger("trigger_timezone"))?;
    let timezone = zone
        .iana_name()
        .map(str::to_string)
        .ok_or(StorageError::Trigger("trigger_timezone"))?;

    validate_template(draft.template)?;
    let redacted = redactor.redact(&json!(draft.template))?;
    let template = redacted
        .as_str()
        .ok_or(StorageError::Trigger("trigger_template"))?
        .to_string();
    validate_template(&template)?;

    match (draft.window_start, draft.window_end) {
        (Some(start), Some(end)) => {
            if start < 0 || end > 1440 || start >= end {
                return Err(StorageError::Trigger("trigger_window"));
            }
        }
        (None, None) => {}
        _ => return Err(StorageError::Trigger("trigger_window")),
    }
    match (draft.budget_tokens, draft.tokens_per_firing) {
        (Some(total), Some(per)) => {
            if !(0..=MAX_TRIGGER_BUDGET_TOKENS).contains(&total)
                || !(1..=MAX_TRIGGER_BUDGET_TOKENS).contains(&per)
                || per > total
            {
                return Err(StorageError::Trigger("trigger_budget"));
            }
        }
        (None, None) => {}
        _ => return Err(StorageError::Trigger("trigger_budget")),
    }
    if let Some(deadline) = draft.deadline_seconds
        && (!(0..=MAX_TRIGGER_DEADLINE_SECONDS).contains(&deadline))
    {
        return Err(StorageError::Trigger("trigger_deadline"));
    }

    let (local_date, local_time, interval_seconds) = match draft.kind {
        TriggerKind::OneTime => {
            let date = draft
                .local_date
                .ok_or(StorageError::Trigger("trigger_local_date"))?;
            let time = draft
                .local_time
                .ok_or(StorageError::Trigger("trigger_local_time"))?;
            parse_local_date(date)?;
            parse_local_time(time)?;
            if draft.interval_seconds.is_some() {
                return Err(StorageError::Trigger("trigger_interval"));
            }
            (Some(date.to_string()), Some(time.to_string()), None)
        }
        TriggerKind::Recurring => {
            if draft.local_date.is_some() || draft.interval_seconds.is_some() {
                return Err(StorageError::Trigger("trigger_local_time"));
            }
            let time = draft
                .local_time
                .ok_or(StorageError::Trigger("trigger_local_time"))?;
            parse_local_time(time)?;
            (None, Some(time.to_string()), None)
        }
        TriggerKind::Interval => {
            if draft.local_date.is_some() || draft.local_time.is_some() {
                return Err(StorageError::Trigger("trigger_interval"));
            }
            let interval = draft
                .interval_seconds
                .ok_or(StorageError::Trigger("trigger_interval"))?;
            if !(MIN_TRIGGER_INTERVAL_SECONDS..=MAX_TRIGGER_INTERVAL_SECONDS).contains(&interval) {
                return Err(StorageError::Trigger("trigger_interval"));
            }
            (None, None, Some(interval))
        }
    };

    Ok(ValidatedDraft {
        trigger_id: draft.trigger_id.to_string(),
        kind: draft.kind,
        timezone,
        local_date,
        local_time,
        interval_seconds,
        window_start: draft.window_start,
        window_end: draft.window_end,
        missed_policy: draft.missed_policy,
        template,
        budget_tokens: draft.budget_tokens,
        tokens_per_firing: draft.tokens_per_firing,
        deadline_seconds: draft.deadline_seconds,
    })
}

fn validate_actor(actor: &str) -> Result<(), StorageError> {
    if !is_token(actor, MAX_TRIGGER_ACTOR_CHARS) {
        return Err(StorageError::Trigger("trigger_actor"));
    }
    Ok(())
}

const TRIGGER_COLUMNS: &str = "project_id, trigger_id, kind, timezone, local_date, local_time, \
    interval_seconds, anchor_at, window_start, window_end, missed_policy, template, \
    budget_tokens, tokens_per_firing, deadline_seconds, state, last_slot, version, actor, \
    created_at, updated_at, effective_from";

struct TriggerRow {
    project_id: String,
    trigger_id: String,
    kind: String,
    timezone: String,
    local_date: Option<String>,
    local_time: Option<String>,
    interval_seconds: Option<i64>,
    anchor_at: Option<i64>,
    window_start: Option<i64>,
    window_end: Option<i64>,
    missed_policy: String,
    template: String,
    budget_tokens: Option<i64>,
    tokens_per_firing: Option<i64>,
    deadline_seconds: Option<i64>,
    state: String,
    last_slot: Option<i64>,
    version: i64,
    actor: Option<String>,
    created_at: i64,
    updated_at: i64,
    effective_from: i64,
}

impl TriggerRow {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            project_id: row.get(0)?,
            trigger_id: row.get(1)?,
            kind: row.get(2)?,
            timezone: row.get(3)?,
            local_date: row.get(4)?,
            local_time: row.get(5)?,
            interval_seconds: row.get(6)?,
            anchor_at: row.get(7)?,
            window_start: row.get(8)?,
            window_end: row.get(9)?,
            missed_policy: row.get(10)?,
            template: row.get(11)?,
            budget_tokens: row.get(12)?,
            tokens_per_firing: row.get(13)?,
            deadline_seconds: row.get(14)?,
            state: row.get(15)?,
            last_slot: row.get(16)?,
            version: row.get(17)?,
            actor: row.get(18)?,
            created_at: row.get(19)?,
            updated_at: row.get(20)?,
            effective_from: row.get(21)?,
        })
    }

    fn into_definition(self) -> Result<TriggerDefinition, StorageError> {
        Ok(TriggerDefinition {
            project_id: self.project_id,
            trigger_id: self.trigger_id,
            kind: TriggerKind::parse(&self.kind)?,
            timezone: self.timezone,
            local_date: self.local_date,
            local_time: self.local_time,
            interval_seconds: self.interval_seconds,
            anchor_at: self.anchor_at,
            window_start: self.window_start,
            window_end: self.window_end,
            missed_policy: MissedPolicy::parse(&self.missed_policy)?,
            template: self.template,
            budget_tokens: self.budget_tokens,
            tokens_per_firing: self.tokens_per_firing,
            deadline_seconds: self.deadline_seconds,
            state: TriggerState::parse(&self.state)?,
            last_slot: self.last_slot,
            version: u32::try_from(self.version)
                .map_err(|_| StorageError::InvalidStoredValue("trigger version".into()))?,
            actor: self.actor,
            created_at: self.created_at,
            updated_at: self.updated_at,
            effective_from: self.effective_from,
        })
    }
}

fn load_trigger_conn(
    conn: &Connection,
    project_id: &str,
    trigger_id: &str,
) -> Result<Option<TriggerDefinition>, StorageError> {
    let sql = format!(
        "SELECT {TRIGGER_COLUMNS} FROM trigger_definitions WHERE project_id = ?1 AND trigger_id = ?2"
    );
    let row = conn
        .query_row(&sql, params![project_id, trigger_id], TriggerRow::read)
        .optional()?;
    row.map(TriggerRow::into_definition).transpose()
}

fn require_trigger(
    conn: &Connection,
    project_id: &str,
    trigger_id: &str,
) -> Result<TriggerDefinition, StorageError> {
    load_trigger_conn(conn, project_id, trigger_id)?
        .ok_or(StorageError::Trigger("trigger_not_found"))
}

fn load_triggers_conn(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<TriggerDefinition>, StorageError> {
    let sql = format!(
        "SELECT {TRIGGER_COLUMNS} FROM trigger_definitions WHERE project_id = ?1 ORDER BY trigger_id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![project_id], TriggerRow::read)?;
    let mut triggers = Vec::new();
    for row in rows {
        triggers.push(row?.into_definition()?);
    }
    Ok(triggers)
}

struct SlotResolution {
    slot: i64,
    nonexistent: bool,
    minute_of_day: i64,
}

fn resolve_local(
    tz: &TimeZone,
    date: Date,
    hour: i8,
    minute: i8,
) -> Result<SlotResolution, StorageError> {
    let dt = date.at(hour, minute, 0, 0);
    let ambiguous = tz.to_ambiguous_timestamp(dt);
    let minute_of_day = i64::from(hour) * 60 + i64::from(minute);
    match ambiguous.offset() {
        AmbiguousOffset::Unambiguous { offset } => {
            let ts = offset
                .to_timestamp(dt)
                .map_err(|_| StorageError::Trigger("trigger_local_time"))?;
            Ok(SlotResolution {
                slot: ts.as_second(),
                nonexistent: false,
                minute_of_day,
            })
        }
        AmbiguousOffset::Gap { before, .. } => {
            let ts = before
                .to_timestamp(dt)
                .map_err(|_| StorageError::Trigger("trigger_local_time"))?;
            Ok(SlotResolution {
                slot: ts.as_second(),
                nonexistent: true,
                minute_of_day,
            })
        }
        AmbiguousOffset::Fold { before, .. } => {
            let ts = before
                .to_timestamp(dt)
                .map_err(|_| StorageError::Trigger("trigger_local_time"))?;
            Ok(SlotResolution {
                slot: ts.as_second(),
                nonexistent: false,
                minute_of_day,
            })
        }
    }
}

fn slot_local_date(slot: i64, tz: &TimeZone) -> Result<Date, StorageError> {
    let ts =
        Timestamp::from_second(slot).map_err(|_| StorageError::Trigger("trigger_local_time"))?;
    Ok(ts.to_zoned_datetime(tz.clone()).date())
}

fn slot_minute_of_day(slot: i64, tz: &TimeZone) -> Result<i64, StorageError> {
    let ts =
        Timestamp::from_second(slot).map_err(|_| StorageError::Trigger("trigger_local_time"))?;
    let zoned = ts.to_zoned_datetime(tz.clone());
    Ok(i64::from(zoned.hour()) * 60 + i64::from(zoned.minute()))
}

#[derive(Debug, Clone, Copy)]
struct Due {
    latest_slot: i64,
    count: u32,
    nonexistent: bool,
    minute_of_day: i64,
}

fn compute_due(
    def: &TriggerDefinition,
    tz: &TimeZone,
    now: i64,
) -> Result<Option<Due>, StorageError> {
    match def.kind {
        TriggerKind::OneTime => {
            if def.last_slot.is_some() {
                return Ok(None);
            }
            let date_text = def
                .local_date
                .as_deref()
                .ok_or(StorageError::InvalidStoredValue(
                    "trigger local date".into(),
                ))?;
            let time_text = def
                .local_time
                .as_deref()
                .ok_or(StorageError::InvalidStoredValue(
                    "trigger local time".into(),
                ))?;
            let date = parse_local_date(date_text)
                .map_err(|_| StorageError::InvalidStoredValue("trigger local date".into()))?;
            let (hour, minute) = parse_local_time(time_text)
                .map_err(|_| StorageError::InvalidStoredValue("trigger local time".into()))?;
            let resolution = resolve_local(tz, date, hour, minute)?;
            if resolution.slot <= def.effective_from || resolution.slot > now {
                return Ok(None);
            }
            Ok(Some(Due {
                latest_slot: resolution.slot,
                count: 1,
                nonexistent: resolution.nonexistent,
                minute_of_day: resolution.minute_of_day,
            }))
        }
        TriggerKind::Interval => {
            let anchor = def
                .anchor_at
                .ok_or(StorageError::InvalidStoredValue("trigger anchor".into()))?;
            let interval = def
                .interval_seconds
                .ok_or(StorageError::InvalidStoredValue("trigger interval".into()))?;
            if interval <= 0 || now < anchor {
                return Ok(None);
            }
            let last_index = (now - anchor) / interval;
            if last_index < 1 {
                return Ok(None);
            }
            let first_index = match def.last_slot {
                Some(last) if last >= anchor => (last - anchor) / interval + 1,
                Some(_) => 1,
                None => 1,
            };
            if first_index > last_index {
                return Ok(None);
            }
            let count = (last_index - first_index + 1).min(i64::from(u32::MAX)) as u32;
            let latest_slot = anchor + last_index * interval;
            Ok(Some(Due {
                latest_slot,
                count,
                nonexistent: false,
                minute_of_day: slot_minute_of_day(latest_slot, tz)?,
            }))
        }
        TriggerKind::Recurring => {
            let time_text = def
                .local_time
                .as_deref()
                .ok_or(StorageError::InvalidStoredValue(
                    "trigger local time".into(),
                ))?;
            let (hour, minute) = parse_local_time(time_text)
                .map_err(|_| StorageError::InvalidStoredValue("trigger local time".into()))?;
            let now_date = slot_local_date(now, tz)?;
            let start_date = match def.last_slot {
                Some(last) => slot_local_date(last, tz)?
                    .tomorrow()
                    .map_err(|_| StorageError::Trigger("trigger_local_date"))?,
                None => slot_local_date(def.effective_from, tz)?,
            };
            if start_date > now_date {
                return Ok(None);
            }
            let mut dates = Vec::new();
            let mut cursor = now_date;
            for _ in 0..MAX_TRIGGER_SCAN_DAYS {
                if cursor >= start_date {
                    dates.push(cursor);
                }
                if cursor <= start_date {
                    break;
                }
                cursor = cursor
                    .yesterday()
                    .map_err(|_| StorageError::Trigger("trigger_local_date"))?;
            }
            dates.reverse();
            let mut count = 0u32;
            let mut latest = None;
            for date in dates {
                let resolution = resolve_local(tz, date, hour, minute)?;
                let after_last = match def.last_slot {
                    Some(last) => resolution.slot > last,
                    None => resolution.slot > def.effective_from,
                };
                if !after_last || resolution.slot > now {
                    continue;
                }
                count = count.saturating_add(1);
                latest = Some(resolution);
            }
            Ok(latest.map(|resolution| Due {
                latest_slot: resolution.slot,
                count,
                nonexistent: resolution.nonexistent,
                minute_of_day: resolution.minute_of_day,
            }))
        }
    }
}

fn outside_window(def: &TriggerDefinition, minute_of_day: i64) -> bool {
    match (def.window_start, def.window_end) {
        (Some(start), Some(end)) => minute_of_day < start || minute_of_day >= end,
        _ => false,
    }
}

fn spent_tokens(
    conn: &Connection,
    project_id: &str,
    trigger_id: &str,
) -> Result<i64, StorageError> {
    Ok(conn.query_row(
        "SELECT COALESCE(SUM(debit_tokens), 0) FROM trigger_firings
         WHERE project_id = ?1 AND trigger_id = ?2",
        params![project_id, trigger_id],
        |row| row.get(0),
    )?)
}

fn budget_refused(conn: &Connection, def: &TriggerDefinition) -> Result<bool, StorageError> {
    match (def.budget_tokens, def.tokens_per_firing) {
        (Some(total), Some(per)) => {
            let spent = spent_tokens(conn, &def.project_id, &def.trigger_id)?;
            Ok(total.saturating_sub(spent) < per)
        }
        _ => Ok(false),
    }
}

#[allow(clippy::too_many_arguments)]
fn insert_firing(
    tx: &Transaction<'_>,
    def: &TriggerDefinition,
    scheduled_slot: i64,
    outcome: TriggerOutcome,
    task_id: Option<&str>,
    debit_tokens: i64,
    now: i64,
) -> Result<TriggerFiring, StorageError> {
    tx.execute(
        "INSERT INTO trigger_firings
            (project_id, trigger_id, scheduled_slot, outcome, task_id, debit_tokens, recorded_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            def.project_id,
            def.trigger_id,
            scheduled_slot,
            outcome.as_str(),
            task_id,
            debit_tokens,
            now
        ],
    )?;
    let new_version = def.version + 1;
    tx.execute(
        "UPDATE trigger_definitions
         SET last_slot = ?1, version = ?2, updated_at = ?3
         WHERE project_id = ?4 AND trigger_id = ?5",
        params![
            scheduled_slot,
            i64::from(new_version),
            now,
            def.project_id,
            def.trigger_id
        ],
    )?;
    Ok(TriggerFiring {
        project_id: def.project_id.clone(),
        trigger_id: def.trigger_id.clone(),
        scheduled_slot,
        outcome,
        task_id: task_id.map(str::to_string),
        debit_tokens,
        recorded_at: now,
    })
}

fn create_triggered_task(
    tx: &Transaction<'_>,
    def: &TriggerDefinition,
    task_id: &str,
    scheduled_slot: i64,
    now: i64,
    redactor: &dyn PayloadRedactor,
) -> Result<(), StorageError> {
    let exists: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM tasks WHERE task_id = ?1",
            params![task_id],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_some() {
        return Err(StorageError::Trigger("trigger_task_exists"));
    }
    let settings = serde_json::to_string(&json!({
        "trigger_id": def.trigger_id,
        "trigger_slot": scheduled_slot
    }))?;
    tx.execute(
        "INSERT INTO tasks
            (task_id, project_id, status, step, version, wait_reason, updated_at)
         VALUES (?1, ?2, 'queued', 0, 1, NULL, ?3)",
        params![task_id, def.project_id, now],
    )?;
    crate::emergency_stop::register_task_if_active(tx, &def.project_id, task_id, "queued")?;
    tx.execute(
        "INSERT INTO task_attempts
            (attempt_id, project_id, task_id, attempt_number, mode,
             settings_json, created_at, ended_at)
         VALUES (?1, ?2, ?3, 1, 'initial', ?4, ?5, NULL)",
        params![
            attempt_key(task_id, 1),
            def.project_id,
            task_id,
            settings,
            now
        ],
    )?;
    insert_event_tx(
        tx,
        &def.project_id,
        task_id,
        EventType::TaskCreated,
        json!({
            "project_id": def.project_id,
            "task_id": task_id,
            "trigger_id": def.trigger_id,
            "trigger_slot": scheduled_slot,
            "template": def.template
        }),
        1,
        now,
        redactor,
    )?;
    crate::eta::recompute_eta_tx(tx, &def.project_id, task_id, redactor, now)?;
    Ok(())
}

fn process_due(
    tx: &Transaction<'_>,
    def: &TriggerDefinition,
    due: Due,
    now: i64,
    redactor: &dyn PayloadRedactor,
) -> Result<TriggerFiring, StorageError> {
    if due.nonexistent {
        return insert_firing(
            tx,
            def,
            due.latest_slot,
            TriggerOutcome::SkippedNonexistentTime,
            None,
            0,
            now,
        );
    }
    if due.count > 1 && def.missed_policy == MissedPolicy::Skip {
        return insert_firing(
            tx,
            def,
            due.latest_slot,
            TriggerOutcome::SkippedMissed,
            None,
            0,
            now,
        );
    }
    if outside_window(def, due.minute_of_day) {
        return insert_firing(
            tx,
            def,
            due.latest_slot,
            TriggerOutcome::SkippedOutsideWindow,
            None,
            0,
            now,
        );
    }
    if let Some(deadline) = def.deadline_seconds
        && now > due.latest_slot.saturating_add(deadline)
    {
        return insert_firing(
            tx,
            def,
            due.latest_slot,
            TriggerOutcome::SkippedDeadlinePassed,
            None,
            0,
            now,
        );
    }
    if budget_refused(tx, def)? {
        return insert_firing(
            tx,
            def,
            due.latest_slot,
            TriggerOutcome::RefusedBudget,
            None,
            0,
            now,
        );
    }
    let task_id = trigger_task_id(&def.project_id, &def.trigger_id, due.latest_slot);
    create_triggered_task(tx, def, &task_id, due.latest_slot, now, redactor)?;
    let outcome = if due.count > 1 {
        TriggerOutcome::FiredCoalesced
    } else {
        TriggerOutcome::Fired
    };
    let debit = def.tokens_per_firing.unwrap_or(0);
    insert_firing(
        tx,
        def,
        due.latest_slot,
        outcome,
        Some(&task_id),
        debit,
        now,
    )
}

fn validate_future_one_time(valid: &ValidatedDraft, now: i64) -> Result<(), StorageError> {
    if valid.kind != TriggerKind::OneTime {
        return Ok(());
    }
    let (Some(date_text), Some(time_text)) =
        (valid.local_date.as_deref(), valid.local_time.as_deref())
    else {
        return Err(StorageError::Trigger("trigger_local_date"));
    };
    let date = parse_local_date(date_text)?;
    let (hour, minute) = parse_local_time(time_text)?;
    let zone =
        TimeZone::get(&valid.timezone).map_err(|_| StorageError::Trigger("trigger_timezone"))?;
    let resolution = resolve_local(&zone, date, hour, minute)?;
    if resolution.slot <= now {
        return Err(StorageError::Trigger("trigger_past_slot"));
    }
    Ok(())
}

impl Database {
    /// Create a trigger definition. New definitions always start `disabled`;
    /// no tick, restart or config file activates them implicitly.
    pub fn create_trigger(
        &mut self,
        project_id: &str,
        draft: &TriggerDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<TriggerDefinition, StorageError> {
        require_trigger_schema(&self.conn)?;
        let valid = validate_draft(draft, redactor)?;
        let now = clock.now_unix_seconds();
        validate_future_one_time(&valid, now)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM trigger_definitions WHERE project_id = ?1 AND trigger_id = ?2",
                params![project_id, valid.trigger_id],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_some() {
            return Err(StorageError::Trigger("trigger_already_exists"));
        }
        let anchor_at = (valid.kind == TriggerKind::Interval).then_some(now);
        tx.execute(
            "INSERT INTO trigger_definitions
                (project_id, trigger_id, kind, timezone, local_date, local_time,
                 interval_seconds, anchor_at, window_start, window_end, missed_policy,
                 template, budget_tokens, tokens_per_firing, deadline_seconds, state,
                 last_slot, version, actor, created_at, updated_at, effective_from)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                     'disabled', NULL, 1, NULL, ?16, ?16, ?16)",
            params![
                project_id,
                valid.trigger_id,
                valid.kind.as_str(),
                valid.timezone,
                valid.local_date,
                valid.local_time,
                valid.interval_seconds,
                anchor_at,
                valid.window_start,
                valid.window_end,
                valid.missed_policy.as_str(),
                valid.template,
                valid.budget_tokens,
                valid.tokens_per_firing,
                valid.deadline_seconds,
                now
            ],
        )?;
        tx.commit()?;
        require_trigger(&self.conn, project_id, &valid.trigger_id)
    }

    /// Update the schedule fields of an existing trigger under the current
    /// version. The explicit state is preserved, the interval anchor resets to
    /// the update time, `last_slot` resets and `effective_from` advances to the
    /// update time so previously processed or pre-update slots are never
    /// re-evaluated; cancelled triggers refuse.
    pub fn update_trigger(
        &mut self,
        request: TriggerUpdateRequest<'_>,
        draft: &TriggerDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<TriggerDefinition, StorageError> {
        require_trigger_schema(&self.conn)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let current = require_trigger(&tx, request.project_id, request.trigger_id)?;
        if current.version != request.expected_version {
            return Err(StorageError::TriggerVersionConflict {
                trigger_id: current.trigger_id,
                expected: request.expected_version,
                found: current.version,
            });
        }
        validate_actor(request.actor)?;
        if current.state == TriggerState::Cancelled {
            return Err(StorageError::Trigger("trigger_cancelled"));
        }
        if draft.trigger_id != request.trigger_id {
            return Err(StorageError::Trigger("trigger_id"));
        }
        let valid = validate_draft(draft, redactor)?;
        validate_future_one_time(&valid, now)?;
        let anchor_at = (valid.kind == TriggerKind::Interval).then_some(now);
        tx.execute(
            "UPDATE trigger_definitions
             SET kind = ?1, timezone = ?2, local_date = ?3, local_time = ?4,
                 interval_seconds = ?5, anchor_at = ?6, window_start = ?7,
                 window_end = ?8, missed_policy = ?9, template = ?10,
                 budget_tokens = ?11, tokens_per_firing = ?12, deadline_seconds = ?13,
                 last_slot = NULL, version = ?14, actor = ?15, updated_at = ?16,
                 effective_from = ?17
             WHERE project_id = ?18 AND trigger_id = ?19",
            params![
                valid.kind.as_str(),
                valid.timezone,
                valid.local_date,
                valid.local_time,
                valid.interval_seconds,
                anchor_at,
                valid.window_start,
                valid.window_end,
                valid.missed_policy.as_str(),
                valid.template,
                valid.budget_tokens,
                valid.tokens_per_firing,
                valid.deadline_seconds,
                i64::from(current.version + 1),
                request.actor,
                now,
                now,
                request.project_id,
                request.trigger_id
            ],
        )?;
        tx.commit()?;
        require_trigger(&self.conn, request.project_id, request.trigger_id)
    }

    /// Explicit owner activation: requires the current version and an actor
    /// token; only a disabled trigger can be activated.
    pub fn activate_trigger(
        &mut self,
        control: TriggerControl<'_>,
        clock: &dyn Clock,
    ) -> Result<TriggerDefinition, StorageError> {
        require_trigger_schema(&self.conn)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let current = require_trigger(&tx, control.project_id, control.trigger_id)?;
        if current.version != control.expected_version {
            return Err(StorageError::TriggerVersionConflict {
                trigger_id: current.trigger_id,
                expected: control.expected_version,
                found: current.version,
            });
        }
        validate_actor(control.actor)?;
        match current.state {
            TriggerState::Disabled => {}
            TriggerState::Enabled => return Err(StorageError::Trigger("trigger_already_enabled")),
            TriggerState::Cancelled => return Err(StorageError::Trigger("trigger_cancelled")),
        }
        tx.execute(
            "UPDATE trigger_definitions
             SET state = 'enabled', version = ?1, actor = ?2, updated_at = ?3
             WHERE project_id = ?4 AND trigger_id = ?5",
            params![
                i64::from(current.version + 1),
                control.actor,
                now,
                control.project_id,
                control.trigger_id
            ],
        )?;
        tx.commit()?;
        require_trigger(&self.conn, control.project_id, control.trigger_id)
    }

    /// Pause an enabled trigger (back to disabled) under the current version.
    pub fn pause_trigger(
        &mut self,
        control: TriggerControl<'_>,
        clock: &dyn Clock,
    ) -> Result<TriggerDefinition, StorageError> {
        require_trigger_schema(&self.conn)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = require_trigger(&tx, control.project_id, control.trigger_id)?;
        if current.version != control.expected_version {
            return Err(StorageError::TriggerVersionConflict {
                trigger_id: current.trigger_id,
                expected: control.expected_version,
                found: current.version,
            });
        }
        validate_actor(control.actor)?;
        match current.state {
            TriggerState::Enabled => {}
            TriggerState::Disabled => return Err(StorageError::Trigger("trigger_not_enabled")),
            TriggerState::Cancelled => return Err(StorageError::Trigger("trigger_cancelled")),
        }
        tx.execute(
            "UPDATE trigger_definitions
             SET state = 'disabled', version = ?1, actor = ?2, updated_at = ?3
             WHERE project_id = ?4 AND trigger_id = ?5",
            params![
                i64::from(current.version + 1),
                control.actor,
                now,
                control.project_id,
                control.trigger_id
            ],
        )?;
        tx.commit()?;
        require_trigger(&self.conn, control.project_id, control.trigger_id)
    }

    /// Cancel a trigger terminally; cancelled triggers never fire again.
    pub fn cancel_trigger(
        &mut self,
        control: TriggerControl<'_>,
        clock: &dyn Clock,
    ) -> Result<TriggerDefinition, StorageError> {
        require_trigger_schema(&self.conn)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = require_trigger(&tx, control.project_id, control.trigger_id)?;
        if current.version != control.expected_version {
            return Err(StorageError::TriggerVersionConflict {
                trigger_id: current.trigger_id,
                expected: control.expected_version,
                found: current.version,
            });
        }
        validate_actor(control.actor)?;
        if current.state == TriggerState::Cancelled {
            return Err(StorageError::Trigger("trigger_cancelled"));
        }
        tx.execute(
            "UPDATE trigger_definitions
             SET state = 'cancelled', version = ?1, actor = ?2, updated_at = ?3
             WHERE project_id = ?4 AND trigger_id = ?5",
            params![
                i64::from(current.version + 1),
                control.actor,
                now,
                control.project_id,
                control.trigger_id
            ],
        )?;
        tx.commit()?;
        require_trigger(&self.conn, control.project_id, control.trigger_id)
    }

    pub fn get_trigger(
        &self,
        project_id: &str,
        trigger_id: &str,
    ) -> Result<TriggerDefinition, StorageError> {
        require_trigger_schema(&self.conn)?;
        require_trigger(&self.conn, project_id, trigger_id)
    }

    pub fn list_triggers(&self, project_id: &str) -> Result<Vec<TriggerDefinition>, StorageError> {
        require_trigger_schema(&self.conn)?;
        load_triggers_conn(&self.conn, project_id)
    }

    /// Explicit host tick: evaluate every enabled trigger of the project under
    /// the injected clock in one immediate transaction. Disabled and cancelled
    /// triggers produce nothing. A repeated tick for an already processed slot
    /// inserts no second firing or task.
    pub fn evaluate_due_triggers(
        &mut self,
        project_id: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Vec<TriggerFiring>, StorageError> {
        require_trigger_schema(&self.conn)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let triggers = load_triggers_conn(&tx, project_id)?;
        let mut firings = Vec::new();
        for def in triggers {
            if def.state != TriggerState::Enabled {
                continue;
            }
            let zone = TimeZone::get(&def.timezone)
                .map_err(|_| StorageError::Trigger("trigger_timezone"))?;
            let Some(due) = compute_due(&def, &zone, now)? else {
                continue;
            };
            firings.push(process_due(&tx, &def, due, now, redactor)?);
        }
        tx.commit()?;
        Ok(firings)
    }

    /// Read-only dry run over the requested evaluation time: reports exactly
    /// what a tick at `now` would decide without writing firings, tasks,
    /// versions or budgets.
    pub fn dry_run_triggers(
        &self,
        project_id: &str,
        now: i64,
    ) -> Result<Vec<TriggerPlan>, StorageError> {
        require_trigger_schema(&self.conn)?;
        let tx = self.conn.unchecked_transaction()?;
        let triggers = load_triggers_conn(&tx, project_id)?;
        let mut plans = Vec::with_capacity(triggers.len());
        for def in triggers {
            let (outcome, scheduled_slot, due_slots) = match def.state {
                TriggerState::Disabled => (TriggerPlanOutcome::Disabled, None, 0),
                TriggerState::Cancelled => (TriggerPlanOutcome::Cancelled, None, 0),
                TriggerState::Enabled => {
                    let zone = TimeZone::get(&def.timezone)
                        .map_err(|_| StorageError::Trigger("trigger_timezone"))?;
                    match compute_due(&def, &zone, now)? {
                        None => (TriggerPlanOutcome::NoDue, None, 0),
                        Some(due) => {
                            let outcome = if due.nonexistent {
                                TriggerPlanOutcome::WouldSkipNonexistentTime
                            } else if due.count > 1 && def.missed_policy == MissedPolicy::Skip {
                                TriggerPlanOutcome::WouldSkipMissed
                            } else if outside_window(&def, due.minute_of_day) {
                                TriggerPlanOutcome::WouldSkipOutsideWindow
                            } else if def.deadline_seconds.is_some_and(|deadline| {
                                now > due.latest_slot.saturating_add(deadline)
                            }) {
                                TriggerPlanOutcome::WouldSkipDeadlinePassed
                            } else if budget_refused(&tx, &def)? {
                                TriggerPlanOutcome::WouldRefuseBudget
                            } else if due.count > 1 {
                                TriggerPlanOutcome::WouldFireCoalesced
                            } else {
                                TriggerPlanOutcome::WouldFire
                            };
                            (outcome, Some(due.latest_slot), due.count)
                        }
                    }
                }
            };
            plans.push(TriggerPlan {
                project_id: def.project_id,
                trigger_id: def.trigger_id,
                state: def.state,
                outcome,
                scheduled_slot,
                due_slots,
            });
        }
        Ok(plans)
    }

    /// Bounded read-only firing history (the most recent 64 rows, oldest
    /// first). Missing or cross-project triggers fail closed.
    pub fn list_trigger_firings(
        &self,
        project_id: &str,
        trigger_id: &str,
    ) -> Result<Vec<TriggerFiring>, StorageError> {
        require_trigger_schema(&self.conn)?;
        let _definition = require_trigger(&self.conn, project_id, trigger_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT project_id, trigger_id, scheduled_slot, outcome, task_id,
                    debit_tokens, recorded_at
             FROM (
                 SELECT project_id, trigger_id, scheduled_slot, outcome, task_id,
                        debit_tokens, recorded_at
                 FROM trigger_firings
                 WHERE project_id = ?1 AND trigger_id = ?2
                 ORDER BY scheduled_slot DESC
                 LIMIT ?3
             )
             ORDER BY scheduled_slot ASC",
        )?;
        let rows = stmt.query_map(
            params![project_id, trigger_id, MAX_TRIGGER_HISTORY as i64],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                ))
            },
        )?;
        let mut firings = Vec::new();
        for row in rows {
            let (
                project_id,
                trigger_id,
                scheduled_slot,
                outcome,
                task_id,
                debit_tokens,
                recorded_at,
            ) = row?;
            firings.push(TriggerFiring {
                project_id,
                trigger_id,
                scheduled_slot,
                outcome: TriggerOutcome::parse(&outcome)?,
                task_id,
                debit_tokens,
                recorded_at,
            });
        }
        Ok(firings)
    }
}
