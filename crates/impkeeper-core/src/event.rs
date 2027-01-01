use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::EVENT_SCHEMA_VERSION;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventType {
    TaskCreated,
    TaskStatusChanged,
    TaskSteered,
    TaskStrategyChanged,
    TaskGoalRecorded,
    ResourceLeaseChanged,
    ImpactBudgetChanged,
    TaskHandoverRecorded,
    EtaUpdated,
    FailoverDecisionRecorded,
    RouteSelectionExplained,
    CostEvidenceRecorded,
    ContextRotated,
    CheckpointSaved,
    EffectPrepared,
    EffectDispatched,
    EffectConfirmed,
    EffectRejected,
    EffectUncertain,
    EffectReconciled,
    EffectCompensated,
    OwnerInteractionRecorded,
    RestartRecoveryRecorded,
    AchievementUnlocked,
    FileChangeApplied,
}

impl EventType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TaskCreated => "task_created",
            Self::TaskStatusChanged => "task_status_changed",
            Self::TaskSteered => "task_steered",
            Self::TaskStrategyChanged => "task_strategy_changed",
            Self::TaskGoalRecorded => "task_goal_recorded",
            Self::ResourceLeaseChanged => "resource_lease_changed",
            Self::ImpactBudgetChanged => "impact_budget_changed",
            Self::TaskHandoverRecorded => "task_handover_recorded",
            Self::EtaUpdated => "eta_updated",
            Self::FailoverDecisionRecorded => "failover_decision_recorded",
            Self::RouteSelectionExplained => "route_selection_explained",
            Self::CostEvidenceRecorded => "cost_evidence_recorded",
            Self::ContextRotated => "context_rotated",
            Self::CheckpointSaved => "checkpoint_saved",
            Self::EffectPrepared => "effect_prepared",
            Self::EffectDispatched => "effect_dispatched",
            Self::EffectConfirmed => "effect_confirmed",
            Self::EffectRejected => "effect_rejected",
            Self::EffectUncertain => "effect_uncertain",
            Self::EffectReconciled => "effect_reconciled",
            Self::EffectCompensated => "effect_compensated",
            Self::OwnerInteractionRecorded => "owner_interaction_recorded",
            Self::RestartRecoveryRecorded => "restart_recovery_recorded",
            Self::AchievementUnlocked => "achievement_unlocked",
            Self::FileChangeApplied => "file_change_applied",
        }
    }
}

impl fmt::Display for EventType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("unknown event type: {0}")]
pub struct UnknownEventType(pub String);

impl FromStr for EventType {
    type Err = UnknownEventType;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "task_created" => Ok(Self::TaskCreated),
            "task_status_changed" => Ok(Self::TaskStatusChanged),
            "task_steered" => Ok(Self::TaskSteered),
            "task_strategy_changed" => Ok(Self::TaskStrategyChanged),
            "task_goal_recorded" => Ok(Self::TaskGoalRecorded),
            "resource_lease_changed" => Ok(Self::ResourceLeaseChanged),
            "impact_budget_changed" => Ok(Self::ImpactBudgetChanged),
            "task_handover_recorded" => Ok(Self::TaskHandoverRecorded),
            "eta_updated" => Ok(Self::EtaUpdated),
            "failover_decision_recorded" => Ok(Self::FailoverDecisionRecorded),
            "route_selection_explained" => Ok(Self::RouteSelectionExplained),
            "cost_evidence_recorded" => Ok(Self::CostEvidenceRecorded),
            "context_rotated" => Ok(Self::ContextRotated),
            "checkpoint_saved" => Ok(Self::CheckpointSaved),
            "effect_prepared" => Ok(Self::EffectPrepared),
            "effect_dispatched" => Ok(Self::EffectDispatched),
            "effect_confirmed" => Ok(Self::EffectConfirmed),
            "effect_rejected" => Ok(Self::EffectRejected),
            "effect_uncertain" => Ok(Self::EffectUncertain),
            "effect_reconciled" => Ok(Self::EffectReconciled),
            "effect_compensated" => Ok(Self::EffectCompensated),
            "owner_interaction_recorded" => Ok(Self::OwnerInteractionRecorded),
            "restart_recovery_recorded" => Ok(Self::RestartRecoveryRecorded),
            "achievement_unlocked" => Ok(Self::AchievementUnlocked),
            "file_change_applied" => Ok(Self::FileChangeApplied),
            other => Err(UnknownEventType(other.to_string())),
        }
    }
}

/// A new append-only event before redaction, persistence and sequence
/// assignment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewEvent {
    #[serde(rename = "type")]
    pub event_type: EventType,
    pub payload: Value,
}

impl NewEvent {
    pub fn new(event_type: EventType, payload: Value) -> Self {
        Self {
            event_type,
            payload,
        }
    }
}

/// Persisted, redacted event envelope. `seq` is monotonic per database and
/// used as the replay cursor anchor; `schema_version` versions the contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub seq: i64,
    pub project_id: String,
    pub task_id: String,
    #[serde(rename = "type")]
    pub event_type: EventType,
    pub payload: Value,
    pub state_version: u32,
    pub created_at: i64,
    pub schema_version: u32,
}

impl EventEnvelope {
    pub fn new(
        seq: i64,
        project_id: impl Into<String>,
        task_id: impl Into<String>,
        event_type: EventType,
        payload: Value,
        state_version: u32,
        created_at: i64,
    ) -> Self {
        Self {
            seq,
            project_id: project_id.into(),
            task_id: task_id.into(),
            event_type,
            payload,
            state_version,
            created_at,
            schema_version: EVENT_SCHEMA_VERSION,
        }
    }
}
