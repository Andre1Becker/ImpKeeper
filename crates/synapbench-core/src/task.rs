use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Draft,
    Queued,
    Planning,
    Running,
    Waiting,
    WaitingForApproval,
    WaitingForQuota,
    Retrying,
    Verifying,
    Paused,
    Reconciling,
    Stopped,
    Completed,
    Failed,
    Cancelled,
    Blocked,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Queued => "queued",
            Self::Planning => "planning",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::WaitingForApproval => "waiting_for_approval",
            Self::WaitingForQuota => "waiting_for_quota",
            Self::Retrying => "retrying",
            Self::Verifying => "verifying",
            Self::Paused => "paused",
            Self::Reconciling => "reconciling",
            Self::Stopped => "stopped",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Blocked => "blocked",
        }
    }

    /// Terminal states never resume or transition again without an explicit
    /// retry/restart creating a new attempt.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }

    /// Active execution states require a valid, live lease owned by the
    /// executing worker.
    pub fn requires_lease(self) -> bool {
        matches!(self, Self::Planning | Self::Running | Self::Verifying)
    }

    /// User-boundary label preserving the established `waitingFor*` wording.
    pub fn boundary_label(self, wait_reason: Option<WaitReason>) -> String {
        match self {
            Self::WaitingForApproval => "waitingForApproval".to_string(),
            Self::WaitingForQuota => "waitingForQuota".to_string(),
            Self::Waiting => match wait_reason {
                Some(reason) => format!("waitingFor{}", reason.camel_label()),
                None => "waiting".to_string(),
            },
            other => other.as_str().to_string(),
        }
    }
}

impl fmt::Display for TaskStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("unknown task status: {0}")]
pub struct UnknownTaskStatus(pub String);

impl FromStr for TaskStatus {
    type Err = UnknownTaskStatus;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "draft" => Ok(Self::Draft),
            "queued" => Ok(Self::Queued),
            "planning" => Ok(Self::Planning),
            "running" => Ok(Self::Running),
            "waiting" => Ok(Self::Waiting),
            "waiting_for_approval" => Ok(Self::WaitingForApproval),
            "waiting_for_quota" => Ok(Self::WaitingForQuota),
            "retrying" => Ok(Self::Retrying),
            "verifying" => Ok(Self::Verifying),
            "paused" => Ok(Self::Paused),
            "reconciling" => Ok(Self::Reconciling),
            "stopped" => Ok(Self::Stopped),
            "completed" => Ok(Self::Completed),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            "blocked" => Ok(Self::Blocked),
            other => Err(UnknownTaskStatus(other.to_string())),
        }
    }
}

/// Explicit persisted wait reason (Round 5 Q57). A timer or wake-up only
/// triggers revalidation, never permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitReason {
    Input,
    Approval,
    Credential,
    Quota,
    Budget,
    Dependency,
    Resource,
}

impl WaitReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Approval => "approval",
            Self::Credential => "credential",
            Self::Quota => "quota",
            Self::Budget => "budget",
            Self::Dependency => "dependency",
            Self::Resource => "resource",
        }
    }

    pub fn camel_label(self) -> &'static str {
        match self {
            Self::Input => "Input",
            Self::Approval => "Approval",
            Self::Credential => "Credential",
            Self::Quota => "Quota",
            Self::Budget => "Budget",
            Self::Dependency => "Dependency",
            Self::Resource => "Resource",
        }
    }
}

impl fmt::Display for WaitReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("unknown wait reason: {0}")]
pub struct UnknownWaitReason(pub String);

impl FromStr for WaitReason {
    type Err = UnknownWaitReason;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "input" => Ok(Self::Input),
            "approval" => Ok(Self::Approval),
            "credential" => Ok(Self::Credential),
            "quota" => Ok(Self::Quota),
            "budget" => Ok(Self::Budget),
            "dependency" => Ok(Self::Dependency),
            "resource" => Ok(Self::Resource),
            other => Err(UnknownWaitReason(other.to_string())),
        }
    }
}

/// Resume policy persisted with a waiting task. `Auto` only allows
/// revalidation when a condition clears or a stored eligible time is due;
/// `Manual` always waits for an explicit owner resume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResumePolicy {
    Auto,
    Manual,
}

impl ResumePolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
        }
    }
}

impl fmt::Display for ResumePolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("unknown resume policy: {0}")]
pub struct UnknownResumePolicy(pub String);

impl FromStr for ResumePolicy {
    type Err = UnknownResumePolicy;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "auto" => Ok(Self::Auto),
            "manual" => Ok(Self::Manual),
            other => Err(UnknownResumePolicy(other.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_statuses_round_trip_and_keep_boundary_labels() {
        let statuses = [
            TaskStatus::Draft,
            TaskStatus::Queued,
            TaskStatus::Planning,
            TaskStatus::Running,
            TaskStatus::Waiting,
            TaskStatus::WaitingForApproval,
            TaskStatus::WaitingForQuota,
            TaskStatus::Retrying,
            TaskStatus::Verifying,
            TaskStatus::Paused,
            TaskStatus::Reconciling,
            TaskStatus::Stopped,
            TaskStatus::Completed,
            TaskStatus::Failed,
            TaskStatus::Cancelled,
            TaskStatus::Blocked,
        ];
        for status in statuses {
            assert_eq!(
                TaskStatus::from_str(status.as_str()).expect("parse"),
                status
            );
        }
        for (reason, label) in [
            (WaitReason::Input, "waitingForInput"),
            (WaitReason::Approval, "waitingForApproval"),
            (WaitReason::Credential, "waitingForCredential"),
            (WaitReason::Quota, "waitingForQuota"),
            (WaitReason::Budget, "waitingForBudget"),
            (WaitReason::Dependency, "waitingForDependency"),
            (WaitReason::Resource, "waitingForResource"),
        ] {
            assert_eq!(TaskStatus::Waiting.boundary_label(Some(reason)), label);
        }
        assert_eq!(
            TaskStatus::WaitingForQuota.boundary_label(None),
            "waitingForQuota"
        );
        assert_eq!(TaskStatus::Running.boundary_label(None), "running");
    }

    #[test]
    fn terminal_and_lease_flags_are_fixed() {
        assert!(TaskStatus::Completed.is_terminal());
        assert!(TaskStatus::Failed.is_terminal());
        assert!(TaskStatus::Cancelled.is_terminal());
        assert!(!TaskStatus::Paused.is_terminal());
        assert!(TaskStatus::Running.requires_lease());
        assert!(TaskStatus::Planning.requires_lease());
        assert!(TaskStatus::Verifying.requires_lease());
        assert!(!TaskStatus::Queued.requires_lease());
    }

    #[test]
    fn wait_reasons_and_resume_policies_round_trip() {
        for reason in [
            WaitReason::Input,
            WaitReason::Approval,
            WaitReason::Credential,
            WaitReason::Quota,
            WaitReason::Budget,
            WaitReason::Dependency,
            WaitReason::Resource,
        ] {
            assert_eq!(
                WaitReason::from_str(reason.as_str()).expect("parse"),
                reason
            );
        }
        for policy in [ResumePolicy::Auto, ResumePolicy::Manual] {
            assert_eq!(
                ResumePolicy::from_str(policy.as_str()).expect("parse"),
                policy
            );
        }
    }
}
