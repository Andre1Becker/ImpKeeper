//! WP17 first slice: deterministic activity office projection and app-wide
//! achievement reducer over recorded facts.
//!
//! Both models are pure read models: they take recorded rows/events as input,
//! read no wall clock, random source, file, network or authority, and never
//! copy payload free text into their output. The storage crate owns loading
//! facts and persisting profile unlocks and app events.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::EVENT_SCHEMA_VERSION;
use crate::event::{EventEnvelope, EventType};
use crate::task::TaskStatus;

pub const ACTIVITY_SCHEMA_LABEL: &str = "activity_achievements_schema";
pub const ACTIVITY_IDENTITY_LABEL: &str = "activity_identity";
pub const ACTIVITY_PAYLOAD_LABEL: &str = "activity_payload";
pub const ACTIVITY_REDACTION_LABEL: &str = "activity_redaction";
pub const ACTIVITY_PROJECTION_LABEL: &str = "activity_projection_payload";
pub const ACTIVITY_NOTICE_SCOPE_LABEL: &str = "achievement_notice_scope";
pub const ACTIVITY_NOTICE_STATE_LABEL: &str = "achievement_notice_state";

pub const MAX_ACTIVITY_TOKEN_CHARS: usize = 64;
pub const MAX_APP_EVENT_PAGE: u32 = 256;
pub const PERMANENT_DESKS: usize = 4;
pub const SHARED_SEATS: usize = 2;
pub const MAX_OFFICE_DELIVERIES: usize = 8;
pub const MAX_VERIFIED_RECEIPTS: u32 = 16;

const OFFICE_DRINK_CYCLE: [OfficeDrink; 4] = [
    OfficeDrink::Coffee,
    OfficeDrink::Tea,
    OfficeDrink::Water,
    OfficeDrink::Energy,
];

/// Fixed error carrying one of the contract's fixed labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActivityError {
    label: &'static str,
}

impl ActivityError {
    pub fn new(label: &'static str) -> Self {
        Self { label }
    }

    pub fn label(&self) -> &'static str {
        self.label
    }
}

impl fmt::Display for ActivityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label)
    }
}

impl std::error::Error for ActivityError {}

fn payload_error() -> ActivityError {
    ActivityError::new(ACTIVITY_PAYLOAD_LABEL)
}

fn projection_error() -> ActivityError {
    ActivityError::new(ACTIVITY_PROJECTION_LABEL)
}

fn identity_error() -> ActivityError {
    ActivityError::new(ACTIVITY_IDENTITY_LABEL)
}

/// Validates a bounded activity token: 1..=64 characters from
/// `[A-Za-z0-9_.:-]`.
pub fn is_activity_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_ACTIVITY_TOKEN_CHARS
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

pub fn validate_identity_token(value: &str) -> Result<(), ActivityError> {
    if is_activity_token(value) {
        Ok(())
    } else {
        Err(identity_error())
    }
}

fn validate_payload_token(value: &str) -> Result<(), ActivityError> {
    if is_activity_token(value) {
        Ok(())
    } else {
        Err(payload_error())
    }
}

// ---------------------------------------------------------------------------
// Profile app event payloads
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InspectTargetKind {
    Task,
    Message,
    Agent,
}

impl InspectTargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Message => "message",
            Self::Agent => "agent",
        }
    }

    pub fn from_label(value: &str) -> Result<Self, ActivityError> {
        match value {
            "task" => Ok(Self::Task),
            "message" => Ok(Self::Message),
            "agent" => Ok(Self::Agent),
            _ => Err(payload_error()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Approved,
    Denied,
}

impl ApprovalDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Denied => "denied",
        }
    }

    pub fn from_label(value: &str) -> Result<Self, ActivityError> {
        match value {
            "approved" => Ok(Self::Approved),
            "denied" => Ok(Self::Denied),
            _ => Err(payload_error()),
        }
    }
}

/// Recorded owner-interaction kinds with exact payload key sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnerInteraction {
    WorkspaceClosed,
    WorkspaceOpened,
    OpenFinishedTaskDetails {
        task_id: String,
    },
    InspectItem {
        target_kind: InspectTargetKind,
        target_id: String,
    },
    OpenApprovalDetails {
        approval_id: String,
    },
    ApprovalDecisionRecorded {
        approval_id: String,
        decision: ApprovalDecision,
    },
    ReplayActivityStream {
        from_seq: i64,
        latest_seq: i64,
    },
}

impl OwnerInteraction {
    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::WorkspaceClosed => "workspace_closed",
            Self::WorkspaceOpened => "workspace_opened",
            Self::OpenFinishedTaskDetails { .. } => "open_finished_task_details",
            Self::InspectItem { .. } => "inspect_item",
            Self::OpenApprovalDetails { .. } => "open_approval_details",
            Self::ApprovalDecisionRecorded { .. } => "approval_decision_recorded",
            Self::ReplayActivityStream { .. } => "replay_activity_stream",
        }
    }

    /// Validates shape and token bounds; returns the exact payload value.
    pub fn to_payload(&self) -> Result<Value, ActivityError> {
        match self {
            Self::WorkspaceClosed => Ok(json!({ "kind": "workspace_closed" })),
            Self::WorkspaceOpened => Ok(json!({ "kind": "workspace_opened" })),
            Self::OpenFinishedTaskDetails { task_id } => {
                validate_payload_token(task_id)?;
                Ok(json!({ "kind": "open_finished_task_details", "task_id": task_id }))
            }
            Self::InspectItem {
                target_kind,
                target_id,
            } => {
                validate_payload_token(target_id)?;
                Ok(json!({
                    "kind": "inspect_item",
                    "target_kind": target_kind.as_str(),
                    "target_id": target_id,
                }))
            }
            Self::OpenApprovalDetails { approval_id } => {
                validate_payload_token(approval_id)?;
                Ok(json!({ "kind": "open_approval_details", "approval_id": approval_id }))
            }
            Self::ApprovalDecisionRecorded {
                approval_id,
                decision,
            } => {
                validate_payload_token(approval_id)?;
                Ok(json!({
                    "kind": "approval_decision_recorded",
                    "approval_id": approval_id,
                    "decision": decision.as_str(),
                }))
            }
            Self::ReplayActivityStream {
                from_seq,
                latest_seq,
            } => {
                if *from_seq < 0 || *latest_seq < 0 || from_seq >= latest_seq {
                    return Err(payload_error());
                }
                Ok(json!({
                    "kind": "replay_activity_stream",
                    "from_seq": from_seq,
                    "latest_seq": latest_seq,
                }))
            }
        }
    }

    /// Parses an owner interaction payload with exact-key validation.
    pub fn from_payload(payload: &Value) -> Result<Self, ActivityError> {
        let map = payload.as_object().ok_or_else(payload_error)?;
        let kind = map
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(payload_error)?;
        let exact = |keys: &[&str]| -> Result<(), ActivityError> {
            if map.len() == keys.len() && keys.iter().all(|key| map.contains_key(*key)) {
                Ok(())
            } else {
                Err(payload_error())
            }
        };
        let string_field = |key: &str| -> Result<String, ActivityError> {
            map.get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(payload_error)
        };
        match kind {
            "workspace_closed" => {
                exact(&["kind"])?;
                Ok(Self::WorkspaceClosed)
            }
            "workspace_opened" => {
                exact(&["kind"])?;
                Ok(Self::WorkspaceOpened)
            }
            "open_finished_task_details" => {
                exact(&["kind", "task_id"])?;
                let task_id = string_field("task_id")?;
                validate_payload_token(&task_id)?;
                Ok(Self::OpenFinishedTaskDetails { task_id })
            }
            "inspect_item" => {
                exact(&["kind", "target_kind", "target_id"])?;
                let target_kind = InspectTargetKind::from_label(&string_field("target_kind")?)?;
                let target_id = string_field("target_id")?;
                validate_payload_token(&target_id)?;
                Ok(Self::InspectItem {
                    target_kind,
                    target_id,
                })
            }
            "open_approval_details" => {
                exact(&["kind", "approval_id"])?;
                let approval_id = string_field("approval_id")?;
                validate_payload_token(&approval_id)?;
                Ok(Self::OpenApprovalDetails { approval_id })
            }
            "approval_decision_recorded" => {
                exact(&["kind", "approval_id", "decision"])?;
                let approval_id = string_field("approval_id")?;
                validate_payload_token(&approval_id)?;
                let decision = ApprovalDecision::from_label(&string_field("decision")?)?;
                Ok(Self::ApprovalDecisionRecorded {
                    approval_id,
                    decision,
                })
            }
            "replay_activity_stream" => {
                exact(&["kind", "from_seq", "latest_seq"])?;
                let from_seq = map
                    .get("from_seq")
                    .and_then(Value::as_i64)
                    .ok_or_else(payload_error)?;
                let latest_seq = map
                    .get("latest_seq")
                    .and_then(Value::as_i64)
                    .ok_or_else(payload_error)?;
                if from_seq < 0 || latest_seq < 0 || from_seq >= latest_seq {
                    return Err(payload_error());
                }
                Ok(Self::ReplayActivityStream {
                    from_seq,
                    latest_seq,
                })
            }
            _ => Err(payload_error()),
        }
    }
}

/// Persisted profile app event envelope (same schema version as WP01 events).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppEventRecord {
    pub seq: i64,
    pub profile_id: String,
    #[serde(rename = "type")]
    pub event_type: EventType,
    pub payload: Value,
    pub created_at: i64,
    pub schema_version: u32,
}

/// Exact payload of `restart_recovery_recorded`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestartRecoveryRecord {
    pub project_id: String,
    pub task_id: String,
}

impl RestartRecoveryRecord {
    pub fn to_payload(&self) -> Result<Value, ActivityError> {
        validate_identity_token(&self.project_id)?;
        validate_identity_token(&self.task_id)?;
        Ok(json!({
            "project_id": self.project_id,
            "task_id": self.task_id,
        }))
    }

    pub fn from_payload(payload: &Value) -> Result<Self, ActivityError> {
        let map = payload.as_object().ok_or_else(payload_error)?;
        if map.len() != 2 || !map.contains_key("project_id") || !map.contains_key("task_id") {
            return Err(payload_error());
        }
        let project_id = map
            .get("project_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(payload_error)?;
        let task_id = map
            .get("task_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(payload_error)?;
        validate_identity_token(&project_id)?;
        validate_identity_token(&task_id)?;
        Ok(Self {
            project_id,
            task_id,
        })
    }
}

/// Exact payload of `achievement_unlocked`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AchievementUnlockRecord {
    pub goal_id: &'static str,
    pub unlocked_at: i64,
}

impl AchievementUnlockRecord {
    pub fn to_payload(&self) -> Value {
        json!({
            "goal_id": self.goal_id,
            "unlocked_at": self.unlocked_at,
        })
    }

    pub fn from_payload(payload: &Value) -> Result<Self, ActivityError> {
        let map = payload.as_object().ok_or_else(payload_error)?;
        if map.len() != 2 || !map.contains_key("goal_id") || !map.contains_key("unlocked_at") {
            return Err(payload_error());
        }
        let goal_id = map
            .get("goal_id")
            .and_then(Value::as_str)
            .ok_or_else(payload_error)?;
        let goal = achievement_goal(goal_id).ok_or_else(payload_error)?;
        let unlocked_at = map
            .get("unlocked_at")
            .and_then(Value::as_i64)
            .ok_or_else(payload_error)?;
        if unlocked_at < 0 {
            return Err(payload_error());
        }
        Ok(Self {
            goal_id: goal.id,
            unlocked_at,
        })
    }
}

/// Validates one app event envelope and its exact payload shape.
pub fn validate_app_event_record(record: &AppEventRecord) -> Result<(), ActivityError> {
    if record.seq < 1 || record.created_at < 0 || record.schema_version != EVENT_SCHEMA_VERSION {
        return Err(payload_error());
    }
    validate_identity_token(&record.profile_id)?;
    match record.event_type {
        EventType::OwnerInteractionRecorded => {
            let interaction = OwnerInteraction::from_payload(&record.payload)?;
            let canonical = interaction.to_payload()?;
            if canonical != record.payload {
                return Err(payload_error());
            }
        }
        EventType::RestartRecoveryRecorded => {
            let recovery = RestartRecoveryRecord::from_payload(&record.payload)?;
            let canonical = recovery.to_payload()?;
            if canonical != record.payload {
                return Err(payload_error());
            }
        }
        EventType::AchievementUnlocked => {
            let unlock = AchievementUnlockRecord::from_payload(&record.payload)?;
            if unlock.to_payload() != record.payload {
                return Err(payload_error());
            }
        }
        _ => return Err(payload_error()),
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Deterministic office projection
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfficeSlotState {
    Started,
    Verified,
    RequiredFailed,
    OptionalFailed,
}

impl OfficeSlotState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Verified => "verified",
            Self::RequiredFailed => "required_failed",
            Self::OptionalFailed => "optional_failed",
        }
    }

    pub fn from_label(value: &str) -> Result<Self, ActivityError> {
        match value {
            "started" => Ok(Self::Started),
            "verified" => Ok(Self::Verified),
            "required_failed" => Ok(Self::RequiredFailed),
            "optional_failed" => Ok(Self::OptionalFailed),
            _ => Err(projection_error()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeTaskFact {
    pub task_id: String,
    pub status: TaskStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeSlotFact {
    pub task_id: String,
    pub slot: String,
    pub state: OfficeSlotState,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub receipts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeProjectionInput {
    pub project_id: String,
    pub events: Vec<EventEnvelope>,
    pub tasks: Vec<OfficeTaskFact>,
    pub slots: Vec<OfficeSlotFact>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfficeWorkerRole {
    Lead,
    Subagent,
}

impl OfficeWorkerRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lead => "lead",
            Self::Subagent => "subagent",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfficeWorkerState {
    Working,
    Waiting,
    Blocked,
    Reconciling,
}

impl OfficeWorkerState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Blocked => "blocked",
            Self::Reconciling => "reconciling",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfficeDrink {
    Coffee,
    Tea,
    Water,
    Energy,
}

impl OfficeDrink {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Coffee => "coffee",
            Self::Tea => "tea",
            Self::Water => "water",
            Self::Energy => "energy",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfficeSeatPool {
    Permanent,
    Shared,
}

impl OfficeSeatPool {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Permanent => "permanent",
            Self::Shared => "shared",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeSeat {
    pub pool: OfficeSeatPool,
    pub index: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeWorker {
    pub worker_id: String,
    pub role: OfficeWorkerRole,
    pub task_id: String,
    pub slot: Option<String>,
    pub seat: OfficeSeat,
    pub state: OfficeWorkerState,
    pub speech_bubble: String,
    pub laptop: bool,
    pub drink: OfficeDrink,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeDesk {
    pub index: u8,
    pub occupant: Option<OfficeWorker>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeSharedDesk {
    pub seats: Vec<OfficeDesk>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeFloor {
    pub project_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeWhiteboard {
    pub completed_task_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeDelivery {
    pub task_id: String,
    pub slot: String,
    pub from_desk: String,
    pub to_desk: String,
    pub receipts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeAmbient {
    pub plant_motion: bool,
    pub window_motion: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeProjection {
    pub floor: OfficeFloor,
    pub desks: Vec<OfficeDesk>,
    pub shared_desk: OfficeSharedDesk,
    pub waiting_count: u32,
    pub workers: Vec<OfficeWorker>,
    pub whiteboard: OfficeWhiteboard,
    pub deliveries: Vec<OfficeDelivery>,
    pub ambient: OfficeAmbient,
}

fn worker_state_for_status(status: TaskStatus) -> Option<OfficeWorkerState> {
    match status {
        TaskStatus::Planning
        | TaskStatus::Running
        | TaskStatus::Verifying
        | TaskStatus::Retrying => Some(OfficeWorkerState::Working),
        TaskStatus::Draft
        | TaskStatus::Queued
        | TaskStatus::Waiting
        | TaskStatus::WaitingForApproval
        | TaskStatus::WaitingForQuota => Some(OfficeWorkerState::Waiting),
        TaskStatus::Paused | TaskStatus::Stopped | TaskStatus::Blocked => {
            Some(OfficeWorkerState::Blocked)
        }
        TaskStatus::Reconciling => Some(OfficeWorkerState::Reconciling),
        TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled => None,
    }
}

fn parse_status_event(event: &EventEnvelope) -> Result<TaskStatus, ActivityError> {
    let to = event
        .payload
        .get("to")
        .and_then(Value::as_str)
        .ok_or_else(projection_error)?;
    to.parse::<TaskStatus>().map_err(|_| projection_error())
}

fn bubble_for_status(status: TaskStatus) -> Option<&'static str> {
    match status {
        TaskStatus::Draft
        | TaskStatus::Queued
        | TaskStatus::Waiting
        | TaskStatus::WaitingForApproval
        | TaskStatus::WaitingForQuota => Some("waiting"),
        TaskStatus::Planning | TaskStatus::Running => Some("working"),
        TaskStatus::Verifying => Some("verifying"),
        TaskStatus::Retrying => Some("retrying"),
        TaskStatus::Paused => Some("paused"),
        TaskStatus::Stopped => Some("stopped"),
        TaskStatus::Blocked => Some("blocked"),
        TaskStatus::Reconciling => Some("checking"),
        TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled => None,
    }
}

fn bubble_verb(event: &EventEnvelope) -> Result<Option<&'static str>, ActivityError> {
    match event.event_type {
        EventType::TaskCreated => Ok(Some("starting")),
        EventType::TaskStatusChanged => Ok(bubble_for_status(parse_status_event(event)?)),
        EventType::TaskSteered => Ok(Some("adjusting")),
        EventType::TaskHandoverRecorded => Ok(Some("handing over")),
        EventType::CheckpointSaved => Ok(Some("saving")),
        EventType::EffectPrepared => Ok(Some("preparing")),
        EventType::EffectDispatched => Ok(Some("calling")),
        EventType::EffectConfirmed => Ok(Some("recording")),
        EventType::EffectRejected | EventType::EffectUncertain => Ok(Some("checking")),
        EventType::EffectReconciled => Ok(Some("confirming")),
        EventType::EffectCompensated => Ok(Some("adjusting")),
        EventType::ContextRotated => Ok(Some("packing")),
        EventType::EtaUpdated
        | EventType::FailoverDecisionRecorded
        | EventType::RouteSelectionExplained
        | EventType::CostEvidenceRecorded
        | EventType::TaskStrategyChanged
        | EventType::TaskGoalRecorded
        | EventType::ResourceLeaseChanged
        | EventType::ImpactBudgetChanged
        | EventType::FileChangeApplied => Ok(None),
        EventType::OwnerInteractionRecorded
        | EventType::RestartRecoveryRecorded
        | EventType::AchievementUnlocked => Err(projection_error()),
    }
}

struct Assignment {
    start: i64,
    end: Option<i64>,
}

struct SeatResult {
    seats: Vec<Option<usize>>,
    admission_ordinals: Vec<u32>,
    waiting_active: u32,
}

fn assign_seats(assignments: &[Assignment], capacity: usize) -> SeatResult {
    // Start order is the slice order; each assignment index is its global
    // arrival rank within the pool.
    let mut events: Vec<(i64, u8, usize)> = Vec::new();
    for (index, assignment) in assignments.iter().enumerate() {
        events.push((assignment.start, 1, index));
        if let Some(end) = assignment.end {
            events.push((end, 0, index));
        }
    }
    events.sort_by_key(|&(time, kind, index)| (time, kind, index));
    let mut seats: Vec<Option<usize>> = vec![None; capacity];
    let mut seat_of: Vec<Option<usize>> = vec![None; assignments.len()];
    let mut ordinals: Vec<u32> = vec![0; assignments.len()];
    let mut seat_admits: Vec<u32> = vec![0; capacity];
    let mut waiting: Vec<usize> = Vec::new();
    let mut ended = vec![false; assignments.len()];

    let admit = |waiting: &mut Vec<usize>,
                 seats: &mut Vec<Option<usize>>,
                 seat_of: &mut Vec<Option<usize>>,
                 ordinals: &mut Vec<u32>,
                 seat_admits: &mut Vec<u32>| {
        loop {
            let free = seats.iter().position(Option::is_none);
            let Some(free_seat) = free else { break };
            let Some(waiting_index) = waiting.first().copied() else {
                break;
            };
            waiting.remove(0);
            seats[free_seat] = Some(waiting_index);
            seat_of[waiting_index] = Some(free_seat);
            ordinals[waiting_index] = seat_admits[free_seat];
            seat_admits[free_seat] += 1;
        }
    };

    for (_, kind, index) in events {
        if kind == 0 {
            ended[index] = true;
            if let Some(seat) = seat_of[index] {
                seats[seat] = None;
            }
            waiting.retain(|&item| item != index);
            admit(
                &mut waiting,
                &mut seats,
                &mut seat_of,
                &mut ordinals,
                &mut seat_admits,
            );
        } else {
            if ended[index] {
                continue;
            }
            waiting.push(index);
            admit(
                &mut waiting,
                &mut seats,
                &mut seat_of,
                &mut ordinals,
                &mut seat_admits,
            );
        }
    }
    let waiting_active = assignments
        .iter()
        .enumerate()
        .filter(|(index, _assignment)| !ended[*index] && seat_of[*index].is_none())
        .count() as u32;
    SeatResult {
        seats: seat_of,
        admission_ordinals: ordinals,
        waiting_active,
    }
}

/// Pure deterministic office projection over one project's recorded facts.
pub fn project_office(input: &OfficeProjectionInput) -> Result<OfficeProjection, ActivityError> {
    validate_identity_token(&input.project_id).map_err(|_| projection_error())?;
    let mut tasks: BTreeMap<&str, TaskStatus> = BTreeMap::new();
    for task in &input.tasks {
        validate_payload_token(&task.task_id).map_err(|_| projection_error())?;
        if tasks.insert(task.task_id.as_str(), task.status).is_some() {
            return Err(projection_error());
        }
    }
    let mut previous_seq = i64::MIN;
    let mut bubble: BTreeMap<&str, &'static str> = BTreeMap::new();
    let mut last_status: BTreeMap<&str, TaskStatus> = BTreeMap::new();
    let mut task_start: BTreeMap<&str, (i64, i64)> = BTreeMap::new();
    let mut task_end: BTreeMap<&str, (i64, i64)> = BTreeMap::new();
    let mut completed_order: Vec<String> = Vec::new();
    let mut completed_seen: BTreeSet<String> = BTreeSet::new();
    for event in &input.events {
        if event.project_id != input.project_id
            || event.schema_version != EVENT_SCHEMA_VERSION
            || event.state_version == 0
            || event.created_at < 0
            || event.seq < 1
            || event.seq <= previous_seq
        {
            return Err(projection_error());
        }
        previous_seq = event.seq;
        validate_payload_token(&event.task_id).map_err(|_| projection_error())?;
        if !tasks.contains_key(event.task_id.as_str()) {
            return Err(projection_error());
        }
        if let Some(verb) = bubble_verb(event)? {
            bubble.insert(event.task_id.as_str(), verb);
        }
        match event.event_type {
            EventType::TaskCreated => {
                task_start
                    .entry(event.task_id.as_str())
                    .or_insert((event.created_at, event.seq));
                last_status.insert(event.task_id.as_str(), TaskStatus::Queued);
            }
            EventType::TaskStatusChanged => {
                let to = parse_status_event(event)?;
                last_status.insert(event.task_id.as_str(), to);
                if to.is_terminal() {
                    task_end
                        .entry(event.task_id.as_str())
                        .or_insert((event.created_at, event.seq));
                }
                if to == TaskStatus::Completed && completed_seen.insert(event.task_id.clone()) {
                    completed_order.push(event.task_id.clone());
                }
            }
            _ => {}
        }
    }

    // Every task needs a recorded creation and its recorded final status must
    // agree with the stored task fact.
    for (task_id, status) in &tasks {
        let start = task_start.get(task_id).ok_or_else(projection_error)?;
        if start.0 < 0 {
            return Err(projection_error());
        }
        let recorded = last_status.get(task_id).ok_or_else(projection_error)?;
        if recorded != status {
            return Err(projection_error());
        }
        if let Some(end) = task_end.get(task_id)
            && end.0 < start.0
        {
            return Err(projection_error());
        }
    }

    // Validate delegation slots.
    let mut slot_seen: BTreeSet<(&str, &str)> = BTreeSet::new();
    let mut slot_facts: Vec<&OfficeSlotFact> = input.slots.iter().collect();
    slot_facts.sort_by_key(|slot| (slot.started_at, slot.task_id.as_str(), slot.slot.as_str()));
    for slot in &slot_facts {
        validate_payload_token(&slot.task_id).map_err(|_| projection_error())?;
        validate_payload_token(&slot.slot).map_err(|_| projection_error())?;
        if !tasks.contains_key(slot.task_id.as_str())
            || !slot_seen.insert((slot.task_id.as_str(), slot.slot.as_str()))
            || slot.receipts > MAX_VERIFIED_RECEIPTS
            || slot.started_at < 0
        {
            return Err(projection_error());
        }
        match (slot.state, slot.finished_at) {
            (OfficeSlotState::Started, None) => {}
            (OfficeSlotState::Started, Some(_)) => return Err(projection_error()),
            (_, Some(finished_at)) if finished_at >= slot.started_at => {}
            _ => return Err(projection_error()),
        }
    }

    // Lead assignments ordered by first recorded appearance.
    let mut lead_order: Vec<(&str, i64, i64, Option<i64>)> = Vec::new();
    for task in &input.tasks {
        let task_id = task.task_id.as_str();
        let (start_time, start_seq) = *task_start.get(task_id).ok_or_else(projection_error)?;
        let end_time = task_end.get(task_id).map(|(time, _)| *time);
        if let Some(end) = end_time
            && end < start_time
        {
            return Err(projection_error());
        }
        lead_order.push((task_id, start_time, start_seq, end_time));
    }
    lead_order.sort_by_key(|&(task_id, start_time, start_seq, _)| (start_time, start_seq, task_id));
    let lead_assignments: Vec<Assignment> = lead_order
        .iter()
        .map(|&(_task_id, start, _, end)| Assignment { start, end })
        .collect();
    let lead_seats = assign_seats(&lead_assignments, PERMANENT_DESKS);

    // Subagent assignments ordered by (started_at, task_id, slot).
    struct SubagentAssignment {
        task_id: String,
        slot: String,
        start: i64,
        effective_end: Option<i64>,
    }
    let mut subagents: Vec<SubagentAssignment> = Vec::new();
    for slot in &slot_facts {
        let parent_terminal = task_end.get(slot.task_id.as_str()).map(|(time, _)| *time);
        let effective_end = match slot.finished_at {
            Some(finished_at) => Some(finished_at),
            None => match parent_terminal {
                Some(terminal) if terminal >= slot.started_at => Some(terminal),
                Some(_) => return Err(projection_error()),
                None => None,
            },
        };
        if let Some(end) = effective_end
            && end < slot.started_at
        {
            return Err(projection_error());
        }
        subagents.push(SubagentAssignment {
            task_id: slot.task_id.clone(),
            slot: slot.slot.clone(),
            start: slot.started_at,
            effective_end,
        });
    }
    subagents.sort_by(|left, right| {
        (left.start, left.task_id.as_str(), left.slot.as_str()).cmp(&(
            right.start,
            right.task_id.as_str(),
            right.slot.as_str(),
        ))
    });
    let subagent_assignments: Vec<Assignment> = subagents
        .iter()
        .map(|subagent| Assignment {
            start: subagent.start,
            end: subagent.effective_end,
        })
        .collect();
    let shared_seats = assign_seats(&subagent_assignments, SHARED_SEATS);

    let mut desks: Vec<OfficeDesk> = (0..PERMANENT_DESKS)
        .map(|index| OfficeDesk {
            index: index as u8,
            occupant: None,
        })
        .collect();
    let mut shared: Vec<OfficeDesk> = (0..SHARED_SEATS)
        .map(|index| OfficeDesk {
            index: index as u8,
            occupant: None,
        })
        .collect();

    let mut workers: Vec<(OfficeWorker, usize)> = Vec::new();
    for (index, &(task_id, _, _, end)) in lead_order.iter().enumerate() {
        if end.is_some() {
            continue;
        }
        let Some(seat) = lead_seats.seats[index] else {
            continue;
        };
        let status = *last_status.get(task_id).ok_or_else(projection_error)?;
        let state = worker_state_for_status(status).ok_or_else(projection_error)?;
        let verb = bubble.get(task_id).copied().unwrap_or("starting");
        let ordinal = lead_seats.admission_ordinals[index];
        let drink = OFFICE_DRINK_CYCLE[(seat + ordinal as usize) % OFFICE_DRINK_CYCLE.len()];
        let worker = OfficeWorker {
            worker_id: format!("lead:{task_id}"),
            role: OfficeWorkerRole::Lead,
            task_id: task_id.to_string(),
            slot: None,
            seat: OfficeSeat {
                pool: OfficeSeatPool::Permanent,
                index: seat as u8,
            },
            state,
            speech_bubble: verb.to_string(),
            laptop: true,
            drink,
        };
        workers.push((worker.clone(), seat));
        desks[seat].occupant = Some(worker);
    }
    for (index, subagent) in subagents.iter().enumerate() {
        if subagent.effective_end.is_some() {
            continue;
        }
        let Some(seat) = shared_seats.seats[index] else {
            continue;
        };
        let status = *last_status
            .get(subagent.task_id.as_str())
            .ok_or_else(projection_error)?;
        let state = worker_state_for_status(status).ok_or_else(projection_error)?;
        let verb = bubble
            .get(subagent.task_id.as_str())
            .copied()
            .unwrap_or("starting");
        let ordinal = shared_seats.admission_ordinals[index];
        let drink = OFFICE_DRINK_CYCLE[(seat + ordinal as usize) % OFFICE_DRINK_CYCLE.len()];
        let worker = OfficeWorker {
            worker_id: format!("subagent:{}:{}", subagent.task_id, subagent.slot),
            role: OfficeWorkerRole::Subagent,
            task_id: subagent.task_id.clone(),
            slot: Some(subagent.slot.clone()),
            seat: OfficeSeat {
                pool: OfficeSeatPool::Shared,
                index: seat as u8,
            },
            state,
            speech_bubble: verb.to_string(),
            laptop: true,
            drink,
        };
        workers.push((worker.clone(), seat));
        shared[seat].occupant = Some(worker);
    }
    workers.sort_by_key(|(worker, seat)| {
        let pool_rank = match worker.seat.pool {
            OfficeSeatPool::Permanent => 0u8,
            OfficeSeatPool::Shared => 1u8,
        };
        (pool_rank, *seat)
    });
    let workers: Vec<OfficeWorker> = workers.into_iter().map(|(worker, _)| worker).collect();

    let mut delivery_facts: Vec<(i64, &str, &str, u32)> = slot_facts
        .iter()
        .filter(|slot| slot.state == OfficeSlotState::Verified && slot.receipts >= 1)
        .map(|slot| {
            (
                slot.finished_at.unwrap_or(0),
                slot.task_id.as_str(),
                slot.slot.as_str(),
                slot.receipts,
            )
        })
        .collect();
    delivery_facts.sort_by_key(|&(finished_at, task_id, slot, _)| (finished_at, task_id, slot));
    if delivery_facts.len() > MAX_OFFICE_DELIVERIES {
        let overflow = delivery_facts.len() - MAX_OFFICE_DELIVERIES;
        delivery_facts.drain(0..overflow);
    }
    let deliveries: Vec<OfficeDelivery> = delivery_facts
        .into_iter()
        .map(|(_, task_id, slot, receipts)| OfficeDelivery {
            task_id: task_id.to_string(),
            slot: slot.to_string(),
            from_desk: "shared".to_string(),
            to_desk: "lead".to_string(),
            receipts,
        })
        .collect();

    Ok(OfficeProjection {
        floor: OfficeFloor {
            project_id: input.project_id.clone(),
        },
        desks,
        shared_desk: OfficeSharedDesk { seats: shared },
        waiting_count: lead_seats.waiting_active + shared_seats.waiting_active,
        workers,
        whiteboard: OfficeWhiteboard {
            completed_task_ids: completed_order,
        },
        deliveries,
        ambient: OfficeAmbient {
            plant_motion: true,
            window_motion: true,
        },
    })
}

// ---------------------------------------------------------------------------
// App-wide achievement catalogue and reducer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AchievementKind {
    Visible,
    Hidden,
}

impl AchievementKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::Hidden => "hidden",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AchievementGoal {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: AchievementKind,
}

pub const ACHIEVEMENT_GOALS: [AchievementGoal; 17] = [
    AchievementGoal {
        id: "first-light",
        name: "First Light",
        kind: AchievementKind::Visible,
    },
    AchievementGoal {
        id: "steady-hands",
        name: "Steady Hands",
        kind: AchievementKind::Visible,
    },
    AchievementGoal {
        id: "four-desks",
        name: "Four Desks",
        kind: AchievementKind::Visible,
    },
    AchievementGoal {
        id: "team-lead",
        name: "Team Lead",
        kind: AchievementKind::Visible,
    },
    AchievementGoal {
        id: "long-haul",
        name: "Long Haul",
        kind: AchievementKind::Visible,
    },
    AchievementGoal {
        id: "pass-the-baton",
        name: "Pass the Baton",
        kind: AchievementKind::Visible,
    },
    AchievementGoal {
        id: "look-before-leaping",
        name: "Look Before Leaping",
        kind: AchievementKind::Visible,
    },
    AchievementGoal {
        id: "within-budget",
        name: "Within Budget",
        kind: AchievementKind::Visible,
    },
    AchievementGoal {
        id: "another-road",
        name: "Another Road",
        kind: AchievementKind::Visible,
    },
    AchievementGoal {
        id: "steering-wheel",
        name: "Steering Wheel",
        kind: AchievementKind::Visible,
    },
    AchievementGoal {
        id: "receipt-reader",
        name: "Receipt Reader",
        kind: AchievementKind::Visible,
    },
    AchievementGoal {
        id: "night-shift",
        name: "Night Shift",
        kind: AchievementKind::Hidden,
    },
    AchievementGoal {
        id: "curious-colleague",
        name: "Curious Colleague",
        kind: AchievementKind::Hidden,
    },
    AchievementGoal {
        id: "fine-print",
        name: "Fine Print",
        kind: AchievementKind::Hidden,
    },
    AchievementGoal {
        id: "red-button",
        name: "Red Button",
        kind: AchievementKind::Hidden,
    },
    AchievementGoal {
        id: "clean-recovery",
        name: "Clean Recovery",
        kind: AchievementKind::Hidden,
    },
    AchievementGoal {
        id: "time-traveller",
        name: "Time Traveller",
        kind: AchievementKind::Hidden,
    },
];

pub fn achievement_goal(goal_id: &str) -> Option<&'static AchievementGoal> {
    ACHIEVEMENT_GOALS.iter().find(|goal| goal.id == goal_id)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AchievementAttemptFact {
    pub project_id: String,
    pub task_id: String,
    pub attempt_number: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifiedReceiptFact {
    pub project_id: String,
    pub task_id: String,
    pub slot: String,
    pub criteria: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmergencyActionFact {
    pub action: String,
    pub recorded_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AchievementFacts {
    pub project_events: Vec<EventEnvelope>,
    pub attempts: Vec<AchievementAttemptFact>,
    pub slots: Vec<OfficeSlotFact>,
    pub verified_receipts: Vec<VerifiedReceiptFact>,
    pub emergency_actions: Vec<EmergencyActionFact>,
    pub app_events: Vec<AppEventRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AchievementProgress {
    pub current: u32,
    pub target: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoalEvaluation {
    pub goal_id: String,
    pub unlocked: bool,
    pub progress: Option<AchievementProgress>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AchievementGoalView {
    pub slot: String,
    pub id: Option<String>,
    pub name: String,
    pub kind: AchievementKind,
    pub unlocked: bool,
    pub unlocked_at: Option<i64>,
    pub progress: Option<AchievementProgress>,
    pub notice_seq: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AchievementPage {
    pub profile_id: String,
    pub total_count: u32,
    pub unlocked_count: u32,
    pub unseen_count: u32,
    pub goals: Vec<AchievementGoalView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AchievementNoticeState {
    pub profile_id: String,
    pub seen_through_seq: i64,
    pub unseen_count: u32,
}

fn event_reason(event: &EventEnvelope) -> Result<Option<String>, ActivityError> {
    match event.payload.get("reason") {
        None => Ok(None),
        Some(Value::String(reason)) => Ok(Some(reason.clone())),
        Some(_) => Err(payload_error()),
    }
}

fn payload_str<'a>(event: &'a EventEnvelope, key: &str) -> Result<&'a str, ActivityError> {
    event
        .payload
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(payload_error)
}

fn validate_project_event(
    event: &EventEnvelope,
    previous_seq: &mut Option<i64>,
) -> Result<(), ActivityError> {
    if event.accounted_seq_check(previous_seq) {
        return Err(payload_error());
    }
    validate_payload_token(&event.project_id)?;
    validate_payload_token(&event.task_id)?;
    if event.schema_version != EVENT_SCHEMA_VERSION
        || event.state_version == 0
        || event.seq < 1
        || event.created_at < 0
    {
        return Err(payload_error());
    }
    Ok(())
}

trait EnvelopeSeqCheck {
    fn accounted_seq_check(&self, previous_seq: &mut Option<i64>) -> bool;
}

impl EnvelopeSeqCheck for EventEnvelope {
    fn accounted_seq_check(&self, previous_seq: &mut Option<i64>) -> bool {
        if let Some(previous) = *previous_seq
            && self.seq <= previous
        {
            return true;
        }
        *previous_seq = Some(self.seq);
        false
    }
}

fn is_route_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

type TaskPair = (String, String);
type StatusTransition = (i64, i64, bool);

/// Pure achievement reducer over recorded facts. Returns one evaluation per
/// catalogue goal in fixed order with bounded visible progress.
pub fn evaluate_achievement_facts(
    profile_id: &str,
    facts: &AchievementFacts,
) -> Result<Vec<GoalEvaluation>, ActivityError> {
    validate_identity_token(profile_id)?;

    // Validate project events in their recorded global sequence order; an
    // unsorted or duplicate stream fails closed instead of being reordered.
    let events: Vec<&EventEnvelope> = facts.project_events.iter().collect();
    let mut previous_seq = None;
    for event in &events {
        validate_project_event(event, &mut previous_seq)?;
    }
    let mut previous_app_seq = 0i64;
    for app in &facts.app_events {
        if app.seq <= previous_app_seq || app.profile_id != profile_id {
            return Err(payload_error());
        }
        previous_app_seq = app.seq;
        validate_app_event_record(app)?;
    }

    let mut tasks: BTreeSet<(String, String)> = BTreeSet::new();
    let mut completions: BTreeMap<(String, String), i64> = BTreeMap::new();
    let mut completion_events: Vec<(String, String, i64, i64)> = Vec::new();
    let mut status_before: BTreeMap<(String, String), TaskStatus> = BTreeMap::new();
    let mut steering_running: BTreeMap<(String, String), i64> = BTreeMap::new();
    let mut session_rotation_handovers: BTreeMap<(String, String), i64> = BTreeMap::new();
    let mut differing_failover_handovers: BTreeMap<(String, String), i64> = BTreeMap::new();
    let mut uncertain: BTreeMap<(String, String, String), Vec<i64>> = BTreeMap::new();
    let mut reconciled: BTreeMap<(String, String, String), Vec<i64>> = BTreeMap::new();
    let mut task_terminal_time: BTreeMap<String, i64> = BTreeMap::new();
    let mut retry_scheduled: BTreeMap<(String, String), Vec<i64>> = BTreeMap::new();
    let mut known_cost: BTreeSet<(String, String)> = BTreeSet::new();
    let mut budget_wait: BTreeSet<(String, String)> = BTreeSet::new();
    let mut budget_excluded: BTreeSet<(String, String)> = BTreeSet::new();
    // Per task working transitions: (time, seq, working)
    let mut status_transitions: BTreeMap<TaskPair, Vec<StatusTransition>> = BTreeMap::new();
    // Total-order entries for night-shift/clean-recovery: (recorded_at, rank, seq, kind)
    let mut total_events: Vec<(i64, u8, i64, &EventEnvelope)> = Vec::new();

    for event in &events {
        let key = (event.project_id.clone(), event.task_id.clone());
        tasks.insert(key.clone());
        total_events.push((event.created_at, 1, event.seq, event));
        match event.event_type {
            EventType::TaskCreated => {
                status_before.insert(key.clone(), TaskStatus::Queued);
                status_transitions.entry(key.clone()).or_default().push((
                    event.created_at,
                    event.seq,
                    false,
                ));
            }
            EventType::TaskStatusChanged => {
                let to_label = payload_str(event, "to")?;
                let to = to_label
                    .parse::<TaskStatus>()
                    .map_err(|_| payload_error())?;
                let reason = event_reason(event)?;
                if to == TaskStatus::Completed {
                    let first = completions.entry(key.clone()).or_insert(event.seq);
                    if *first == event.seq {
                        completion_events.push((
                            event.project_id.clone(),
                            event.task_id.clone(),
                            event.seq,
                            event.created_at,
                        ));
                    }
                }
                if to.is_terminal() {
                    task_terminal_time
                        .entry(event.task_id.clone())
                        .or_insert(event.created_at);
                }
                if matches!(to, TaskStatus::WaitingForQuota) && reason.as_deref() == Some("budget")
                {
                    budget_wait.insert(key.clone());
                }
                if matches!(
                    reason.as_deref(),
                    Some("retry_scheduled" | "restart_scheduled")
                ) {
                    retry_scheduled
                        .entry(key.clone())
                        .or_default()
                        .push(event.seq);
                }
                status_transitions.entry(key.clone()).or_default().push((
                    event.created_at,
                    event.seq,
                    matches!(
                        to,
                        TaskStatus::Planning | TaskStatus::Running | TaskStatus::Verifying
                    ),
                ));
                status_before.insert(key.clone(), to);
            }
            EventType::TaskSteered => {
                if status_before.get(&key) == Some(&TaskStatus::Running) {
                    steering_running.entry(key.clone()).or_insert(event.seq);
                }
            }
            EventType::TaskHandoverRecorded => {
                let kind = payload_str(event, "kind")?;
                match kind {
                    "session_rotation" => {
                        session_rotation_handovers
                            .entry(key.clone())
                            .or_insert(event.seq);
                    }
                    "failover" => {
                        let source_provider = payload_str(event, "source_provider")?;
                        let source_model = payload_str(event, "source_model")?;
                        let target_provider = payload_str(event, "target_provider")?;
                        let target_model = payload_str(event, "target_model")?;
                        for token in [source_provider, source_model, target_provider, target_model]
                        {
                            if !is_route_token(token) {
                                return Err(payload_error());
                            }
                        }
                        if source_provider != target_provider || source_model != target_model {
                            differing_failover_handovers
                                .entry(key.clone())
                                .or_insert(event.seq);
                        }
                    }
                    "provider_change" => {}
                    _ => return Err(payload_error()),
                }
            }
            EventType::EffectUncertain => {
                let idem_key = payload_str(event, "idem_key")?;
                validate_payload_token(idem_key)?;
                uncertain
                    .entry((
                        event.project_id.clone(),
                        event.task_id.clone(),
                        idem_key.to_string(),
                    ))
                    .or_default()
                    .push(event.seq);
            }
            EventType::EffectReconciled => {
                let idem_key = payload_str(event, "idem_key")?;
                validate_payload_token(idem_key)?;
                reconciled
                    .entry((
                        event.project_id.clone(),
                        event.task_id.clone(),
                        idem_key.to_string(),
                    ))
                    .or_default()
                    .push(event.seq);
            }
            EventType::CostEvidenceRecorded => {
                let cost_label = payload_str(event, "cost_label")?;
                if !matches!(
                    cost_label,
                    "measured" | "provider_reported" | "calculated" | "estimated" | "unknown"
                ) {
                    return Err(payload_error());
                }
                if matches!(cost_label, "measured" | "provider_reported" | "calculated") {
                    event
                        .payload
                        .get("cost_micros")
                        .and_then(Value::as_u64)
                        .ok_or_else(payload_error)?;
                    known_cost.insert(key.clone());
                }
            }
            EventType::FailoverDecisionRecorded => {
                let exclusions = event
                    .payload
                    .get("exclusions")
                    .and_then(Value::as_array)
                    .ok_or_else(payload_error)?;
                for exclusion in exclusions {
                    let reason = exclusion
                        .get("reason")
                        .and_then(Value::as_str)
                        .ok_or_else(payload_error)?;
                    if reason == "budget_insufficient" {
                        budget_excluded.insert(key.clone());
                    }
                }
            }
            EventType::CheckpointSaved
            | EventType::EtaUpdated
            | EventType::RouteSelectionExplained
            | EventType::ContextRotated
            | EventType::TaskStrategyChanged
            | EventType::TaskGoalRecorded
            | EventType::ResourceLeaseChanged
            | EventType::ImpactBudgetChanged
            | EventType::EffectPrepared
            | EventType::EffectDispatched
            | EventType::EffectConfirmed
            | EventType::EffectRejected
            | EventType::EffectCompensated
            | EventType::FileChangeApplied => {}
            EventType::OwnerInteractionRecorded
            | EventType::RestartRecoveryRecorded
            | EventType::AchievementUnlocked => return Err(payload_error()),
        }
    }

    // Validate attempts.
    let mut attempts_by_task: BTreeMap<(String, String), u32> = BTreeMap::new();
    for attempt in &facts.attempts {
        validate_payload_token(&attempt.project_id)?;
        validate_payload_token(&attempt.task_id)?;
        if attempt.attempt_number == 0 {
            return Err(payload_error());
        }
        *attempts_by_task
            .entry((attempt.project_id.clone(), attempt.task_id.clone()))
            .or_insert(0) += 1;
    }

    // Validate slots and receipts.
    for slot in &facts.slots {
        validate_payload_token(&slot.task_id)?;
        validate_payload_token(&slot.slot)?;
        match (slot.state, slot.finished_at) {
            (OfficeSlotState::Started, None) => {}
            (OfficeSlotState::Started, Some(_)) => return Err(payload_error()),
            (_, Some(finished_at)) if finished_at >= slot.started_at => {}
            _ => return Err(payload_error()),
        }
        if slot.receipts > MAX_VERIFIED_RECEIPTS || slot.started_at < 0 {
            return Err(payload_error());
        }
    }
    // Slot facts in the achievement reducer are project-agnostic; join them
    // with tasks through verified receipts and the delegation ledger order.
    for receipt in &facts.verified_receipts {
        validate_payload_token(&receipt.project_id)?;
        validate_payload_token(&receipt.task_id)?;
        validate_payload_token(&receipt.slot)?;
        if receipt.criteria == 0 || receipt.criteria > MAX_VERIFIED_RECEIPTS {
            return Err(payload_error());
        }
    }
    // Emergency stop history actions (ordered as recorded).
    for action in &facts.emergency_actions {
        if !matches!(action.action.as_str(), "activated" | "released") || action.recorded_at < 0 {
            return Err(payload_error());
        }
    }
    let red_button = {
        let mut activated = false;
        let mut released_after = false;
        for action in &facts.emergency_actions {
            match action.action.as_str() {
                "activated" => activated = true,
                "released" if activated => {
                    released_after = true;
                    break;
                }
                _ => {}
            }
        }
        released_after
    };

    let completed_count = completions.len() as u32;
    let first_light = completed_count >= 1;
    let steady_hands = completed_count >= 10;
    let steady_progress = Some(AchievementProgress {
        current: completed_count.min(10),
        target: 10,
    });

    // Four desks concurrency: leads work while their latest recorded status
    // event (ordered by created_at then seq) is planning/running/verifying;
    // slots work over [started_at, effective_end) where a started slot under
    // a terminal parent ends at the parent's terminal timestamp. Evaluated at
    // every recorded working-status transition and every slot start.
    let mut lead_transitions: Vec<(i64, i64, &str, bool)> = Vec::new();
    let mut transitions_by_task: BTreeMap<&str, Vec<(i64, i64, bool)>> = BTreeMap::new();
    for ((_project_id, task_id), transitions) in &status_transitions {
        for &(time, seq, working) in transitions {
            lead_transitions.push((time, seq, task_id.as_str(), working));
            transitions_by_task
                .entry(task_id.as_str())
                .or_default()
                .push((time, seq, working));
        }
    }
    lead_transitions.sort_by_key(|&(time, seq, task_id, working)| (time, seq, !working, task_id));
    for transitions in transitions_by_task.values_mut() {
        transitions.sort_by_key(|&(time, seq, _)| (time, seq));
    }
    let mut slot_intervals: Vec<(i64, Option<i64>)> = Vec::new();
    for slot in &facts.slots {
        let effective_end = match slot.finished_at {
            Some(finished_at) => Some(finished_at),
            None => match task_terminal_time.get(&slot.task_id) {
                Some(terminal) if *terminal >= slot.started_at => Some(*terminal),
                Some(_) => return Err(payload_error()),
                None => None,
            },
        };
        slot_intervals.push((slot.started_at, effective_end));
    }
    let mut candidate_instants: Vec<(i64, i64)> = Vec::new();
    for &(time, seq, _task_id, working) in &lead_transitions {
        if working {
            candidate_instants.push((time, seq));
        }
    }
    for &(start, _) in &slot_intervals {
        candidate_instants.push((start, i64::MAX));
    }
    candidate_instants.sort_unstable();
    candidate_instants.dedup();
    let mut max_concurrent: u32 = 0;
    for (instant, cutoff_seq) in candidate_instants {
        let mut count = 0u32;
        for transitions in transitions_by_task.values() {
            let latest = transitions
                .iter()
                .rev()
                .find(|&&(time, seq, _)| time < instant || (time == instant && seq <= cutoff_seq))
                .copied();
            if latest.is_some_and(|(_, _, working)| working) {
                count += 1;
            }
        }
        for &(start, end) in &slot_intervals {
            if start <= instant && end.is_none_or(|end| instant < end) {
                count += 1;
            }
        }
        max_concurrent = max_concurrent.max(count);
    }
    let four_desks = max_concurrent >= 4;
    let four_desks_progress = Some(AchievementProgress {
        current: max_concurrent.min(4),
        target: 4,
    });

    // Team lead: verified slot with retained receipts.
    let mut verified_slots: BTreeSet<(String, String, String)> = BTreeSet::new();
    for receipt in &facts.verified_receipts {
        if facts.slots.iter().any(|slot| {
            slot.task_id == receipt.task_id
                && slot.slot == receipt.slot
                && slot.state == OfficeSlotState::Verified
        }) {
            verified_slots.insert((
                receipt.project_id.clone(),
                receipt.task_id.clone(),
                receipt.slot.clone(),
            ));
        }
    }
    let team_lead = !verified_slots.is_empty();

    // Long haul: verified completion task with >=3 recorded attempts.
    let mut long_haul = false;
    let mut pass_the_baton = false;
    let mut another_road = false;
    let mut steering_wheel = false;
    let mut look_before_leaping = false;
    let mut within_budget = false;
    for (project_id, task_id, completion_seq, _) in &completion_events {
        let key = (project_id.clone(), task_id.clone());
        if attempts_by_task.get(&key).copied().unwrap_or(0) >= 3 {
            long_haul = true;
        }
        if session_rotation_handovers
            .get(&key)
            .is_some_and(|handover_seq| *completion_seq > *handover_seq)
        {
            pass_the_baton = true;
        }
        if differing_failover_handovers
            .get(&key)
            .is_some_and(|handover_seq| *completion_seq > *handover_seq)
        {
            another_road = true;
        }
        if steering_running
            .get(&key)
            .is_some_and(|steering_seq| *completion_seq > *steering_seq)
        {
            steering_wheel = true;
        }
        for ((uncertain_project, uncertain_task, idem_key), uncertain_seqs) in &uncertain {
            if uncertain_project != project_id || uncertain_task != task_id {
                continue;
            }
            let Some(reconcile_seqs) = reconciled.get(&(
                uncertain_project.clone(),
                uncertain_task.clone(),
                idem_key.clone(),
            )) else {
                continue;
            };
            let mut clean_pair = false;
            for &uncertain_seq in uncertain_seqs {
                for &reconcile_seq in reconcile_seqs {
                    if reconcile_seq > uncertain_seq && *completion_seq > reconcile_seq {
                        let retry_between = retry_scheduled.get(&key).is_some_and(|seqs| {
                            seqs.iter()
                                .any(|seq| *seq > uncertain_seq && *seq < reconcile_seq)
                        });
                        if !retry_between {
                            clean_pair = true;
                            break;
                        }
                    }
                }
                if clean_pair {
                    break;
                }
            }
            if clean_pair {
                look_before_leaping = true;
            }
        }
        if known_cost.contains(&key)
            && !budget_wait.contains(&key)
            && !budget_excluded.contains(&key)
        {
            within_budget = true;
        }
    }

    // Owner interactions and app events in the deterministic total order.
    let mut app_by_seq: Vec<&AppEventRecord> = facts.app_events.iter().collect();
    app_by_seq.sort_by_key(|event| event.seq);
    let mut inspect_targets: BTreeSet<(String, String)> = BTreeSet::new();
    let mut approvals_opened: BTreeSet<String> = BTreeSet::new();
    let mut fine_print = false;
    let mut replay_activity = false;
    let mut open_finished_task_ids: BTreeSet<String> = BTreeSet::new();

    let mut total: Vec<(i64, u8, i64, TotalKind)> = Vec::new();
    for (time, rank, seq, event) in &total_events {
        total.push((*time, *rank, *seq, TotalKind::Project(event)));
    }
    for app in &app_by_seq {
        total.push((app.created_at, 0, app.seq, TotalKind::App(app)));
    }
    total.sort_by_key(|&(time, rank, seq, _)| (time, rank, seq));

    let mut presence_closed = false;
    let mut night_shift = false;
    let mut checkpoint_seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut pending_recoveries: BTreeMap<(String, String), u32> = BTreeMap::new();
    let mut clean_recovery = false;

    for (_, _, _, entry) in &total {
        match entry {
            TotalKind::Project(event) => {
                let key = (event.project_id.clone(), event.task_id.clone());
                if event.event_type == EventType::CheckpointSaved {
                    checkpoint_seen.insert(key.clone());
                }
                if event.event_type == EventType::TaskStatusChanged
                    && payload_str(event, "to")? == "completed"
                {
                    if presence_closed {
                        night_shift = true;
                    }
                    if pending_recoveries.get(&key).copied().unwrap_or(0) > 0 {
                        clean_recovery = true;
                    }
                }
            }
            TotalKind::App(app) => match app.event_type {
                EventType::OwnerInteractionRecorded => {
                    let interaction = OwnerInteraction::from_payload(&app.payload)?;
                    match interaction {
                        OwnerInteraction::WorkspaceClosed => presence_closed = true,
                        OwnerInteraction::WorkspaceOpened => presence_closed = false,
                        OwnerInteraction::OpenFinishedTaskDetails { task_id } => {
                            open_finished_task_ids.insert(task_id);
                        }
                        OwnerInteraction::InspectItem {
                            target_kind,
                            target_id,
                        } => {
                            inspect_targets.insert((target_kind.as_str().to_string(), target_id));
                        }
                        OwnerInteraction::OpenApprovalDetails { approval_id } => {
                            approvals_opened.insert(approval_id);
                        }
                        OwnerInteraction::ApprovalDecisionRecorded { approval_id, .. } => {
                            if approvals_opened.contains(&approval_id) {
                                fine_print = true;
                            }
                        }
                        OwnerInteraction::ReplayActivityStream { .. } => replay_activity = true,
                    }
                }
                EventType::RestartRecoveryRecorded => {
                    let recovery = RestartRecoveryRecord::from_payload(&app.payload)?;
                    let key = (recovery.project_id, recovery.task_id);
                    if checkpoint_seen.contains(&key) {
                        *pending_recoveries.entry(key).or_insert(0) += 1;
                    }
                }
                _ => {}
            },
        }
    }

    let receipt_reader = completions
        .keys()
        .any(|(_, task_id)| open_finished_task_ids.contains(task_id));
    let curious_colleague = inspect_targets.len() >= 5;
    let time_traveller = replay_activity;

    let unlocked: BTreeMap<&str, (bool, Option<AchievementProgress>)> = BTreeMap::from([
        ("first-light", (first_light, None)),
        ("steady-hands", (steady_hands, steady_progress)),
        ("four-desks", (four_desks, four_desks_progress)),
        ("team-lead", (team_lead, None)),
        ("long-haul", (long_haul, None)),
        ("pass-the-baton", (pass_the_baton, None)),
        ("look-before-leaping", (look_before_leaping, None)),
        ("within-budget", (within_budget, None)),
        ("another-road", (another_road, None)),
        ("steering-wheel", (steering_wheel, None)),
        ("receipt-reader", (receipt_reader, None)),
        ("night-shift", (night_shift, None)),
        ("curious-colleague", (curious_colleague, None)),
        ("fine-print", (fine_print, None)),
        ("red-button", (red_button, None)),
        ("clean-recovery", (clean_recovery, None)),
        ("time-traveller", (time_traveller, None)),
    ]);

    Ok(ACHIEVEMENT_GOALS
        .iter()
        .map(|goal| {
            let (is_unlocked, progress) = unlocked.get(goal.id).cloned().unwrap_or((false, None));
            GoalEvaluation {
                goal_id: goal.id.to_string(),
                unlocked: is_unlocked,
                progress,
            }
        })
        .collect())
}

enum TotalKind<'a> {
    Project(&'a EventEnvelope),
    App(&'a AppEventRecord),
}

/// Persisted unlock input for page assembly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedUnlock {
    pub goal_id: String,
    pub unlocked_at: i64,
}

/// Pure page assembly from reducer evaluations, persisted unlock rows and
/// recorded unlock app events.
pub fn assemble_achievement_page(
    profile_id: &str,
    evaluations: &[GoalEvaluation],
    unlocks: &[PersistedUnlock],
    unlock_events: &[(i64, &'static str, i64)],
    seen_through_seq: i64,
) -> Result<AchievementPage, ActivityError> {
    validate_identity_token(profile_id)?;
    if seen_through_seq < 0 {
        return Err(payload_error());
    }
    if evaluations.len() != ACHIEVEMENT_GOALS.len() {
        return Err(payload_error());
    }
    let mut unlock_map: BTreeMap<&str, i64> = BTreeMap::new();
    for unlock in unlocks {
        if achievement_goal(&unlock.goal_id).is_none()
            || unlock.unlocked_at < 0
            || unlock_map
                .insert(unlock.goal_id.as_str(), unlock.unlocked_at)
                .is_some()
        {
            return Err(payload_error());
        }
    }
    let mut notice_map: BTreeMap<&str, i64> = BTreeMap::new();
    let mut unseen_count = 0u32;
    for &(seq, goal_id, unlocked_at) in unlock_events {
        let Some(unlock) = unlock_map.get(goal_id) else {
            return Err(payload_error());
        };
        if *unlock != unlocked_at || seq < 1 || notice_map.insert(goal_id, seq).is_some() {
            return Err(payload_error());
        }
        if seq > seen_through_seq {
            unseen_count += 1;
        }
    }
    if unlock_map.len() != notice_map.len() {
        return Err(payload_error());
    }

    let mut hidden_slot = 0u32;
    let mut goals = Vec::with_capacity(ACHIEVEMENT_GOALS.len());
    let mut unlocked_count = 0u32;
    for (goal, evaluation) in ACHIEVEMENT_GOALS.iter().zip(evaluations) {
        if evaluation.goal_id != goal.id {
            return Err(payload_error());
        }
        let unlocked = unlock_map.contains_key(goal.id);
        if unlocked {
            unlocked_count += 1;
        }
        let slot = match goal.kind {
            AchievementKind::Visible => goal.id.to_string(),
            AchievementKind::Hidden => {
                hidden_slot += 1;
                format!("hidden_{hidden_slot}")
            }
        };
        let view = match (goal.kind, unlocked) {
            (AchievementKind::Hidden, false) => AchievementGoalView {
                slot,
                id: None,
                name: "???".to_string(),
                kind: goal.kind,
                unlocked: false,
                unlocked_at: None,
                progress: None,
                notice_seq: None,
            },
            (_, true) => AchievementGoalView {
                slot,
                id: Some(goal.id.to_string()),
                name: goal.name.to_string(),
                kind: goal.kind,
                unlocked: true,
                unlocked_at: unlock_map.get(goal.id).copied(),
                progress: evaluation.progress.clone(),
                notice_seq: notice_map.get(goal.id).copied(),
            },
            (AchievementKind::Visible, false) => AchievementGoalView {
                slot,
                id: Some(goal.id.to_string()),
                name: goal.name.to_string(),
                kind: goal.kind,
                unlocked: false,
                unlocked_at: None,
                progress: evaluation.progress.clone(),
                notice_seq: None,
            },
        };
        goals.push(view);
    }

    Ok(AchievementPage {
        profile_id: profile_id.to_string(),
        total_count: ACHIEVEMENT_GOALS.len() as u32,
        unlocked_count,
        unseen_count,
        goals,
    })
}
