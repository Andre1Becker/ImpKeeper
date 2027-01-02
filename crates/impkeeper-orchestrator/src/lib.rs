//! WP05 orchestrator: durable task lifecycle, queue and lease flow, versioned
//! checkpoints, task controls and restart recovery.
//!
//! All persistence is delegated to `impkeeper-storage`; this crate owns the
//! typed checkpoint validation, revalidation rules and the recovery pass. No
//! provider, network or schedule is activated here.

use std::collections::HashMap;
use std::path::Path;

use impkeeper_core::DB_SCHEMA_VERSION;
use impkeeper_core::clock::Clock;
use impkeeper_core::ids::RandomSource;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_security::approvals::{ApprovalError, ApprovalStatus, ApprovalStore};
use impkeeper_security::broker::{Broker, CredentialState};
use impkeeper_security::policy::PolicyEngine;
use impkeeper_storage::{
    CheckpointEvidenceRequest, CheckpointVersion, ClaimedTask, Database, EffectReceiver,
    FinishOutcome, ReadBack, ReceiverError, RecoveryOutcome, StorageError, Task, TaskLease,
    WaitRequest,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

pub mod arbitration;
pub mod chat;
pub mod conflicts;
pub mod context;
pub mod delegation;
mod dispatch;
pub mod drift;
pub mod emergency_stop;
pub mod eta;
pub mod extensions;
pub mod extensions_authority;
pub mod failover;
mod file_changes;
mod fork;
pub mod handover;
pub mod health;
pub mod impact;
pub mod knowledge;
pub mod loop_detection;
pub mod quota;
pub mod resources;
pub mod route_policy;
pub mod runner;
pub mod service;
pub mod telemetry;
pub mod triggers;
pub mod worktree;

pub use dispatch::TaskDispatch;
pub use extensions_authority::{ExtensionAuthority, extension_approval_scope};
pub use failover::{
    FailoverHandoverBuildFields, FailoverHandoverFields, FailoverResolution, ProviderFailureDraft,
    ProviderFailureInput, ProviderRequestAdmission, ProviderRequestDraft, QuotaResumeDraft,
    route_breaker_key,
};
pub use impact::{ImpactActionDraft, impact_budget_approval_scope};
pub use impkeeper_context::{
    Allocation, AllocationInput, AllocationLine, AllocationRequest, BenchmarkBaseline,
    BenchmarkRow, CompressionDecision, ContextError, ContextShareKind, ExternalProcessingKind,
    FilterCategory, FilterDescriptor, FilterReport, FilteredText, PressureStage, RotationReason,
    RotationResource,
};
pub use impkeeper_core::quota::{
    FailureClass, LimitScope, ProjectPolicy, QuotaLabel, QuotaWindow, ReservationState,
    ResetWindow, RouteMode, RouteScopeKind, TelemetryLabel, TelemetryPricingRates, TelemetryTokens,
    ThresholdStage,
};
pub use impkeeper_core::{
    CONTEXT_ENGINE_CONTRACT_VERSION, ETA_CONTRACT_VERSION, KNOWLEDGE_CONTRACT_VERSION,
    QUOTA_FAILOVER_CONTRACT_VERSION, SESSION_HANDOVER_CONTRACT_VERSION,
};
pub use impkeeper_extensions::approval;
pub use impkeeper_extensions::{
    ActivationState, Availability, CatalogCandidate, CatalogEntry, CatalogFilter, CatalogMetadata,
    EXTENSION_TYPE_ORDER, ExposureItem, ExposureProjection, ExtensionError,
    ExtensionTelemetryDraft, ExtensionTelemetryStatus, ExtensionTelemetrySummary, ExtensionType,
    FileEntry, FileKind, InstallScope, InstallState, LOCKFILE_SCHEMA_VERSION, LockDependency,
    LockEntry, Lockfile, Manifest, OriginKind, PackageSnapshot, PermissionDiff, PermissionKind,
    PermissionRequest, ScopeContext, ScopeKind, ScopeRef, ScopeRule, SemVer, TOKEN_ESTIMATE_BASIS,
    ValidatedPackage, canonical_json, check_dependencies, compute_integrity_digest,
    compute_permission_digest, content_sha256, dependency_diff, is_update_candidate,
    parse_advisory, parse_compatibility_assessment, parse_lockfile, parse_manifest,
    parse_package_snapshot, parse_provenance, parse_registry_entry, parse_sdk_descriptor,
    permission_diff, platform_compatible, validate_package, worker_entry_point,
    worker_input_digest,
};
pub use impkeeper_extensions::{
    MAX_BODY_BYTES, MAX_FILE_BYTES, MAX_MANIFEST_BYTES, MAX_PACKAGE_BYTES, MAX_PACKAGE_FILES,
    SKILL_FILE_PATH, file_kind_for_path, validate_relative_path,
};
pub use impkeeper_knowledge::{
    AggregateCounts, ExperienceDetails, ExperienceOutcome, ExportDecision, FixtureSemanticScorer,
    IndexBuild, IndexEntry, IndexEntryKind, IndexTelemetryAction, IndexTelemetryDraft,
    IndexTelemetryRecord, InvalidationRecord, KnowledgeError, KnowledgeFlag, KnowledgeFlagRecord,
    KnowledgeLayer, KnowledgeOrigin, KnowledgeRecord, KnowledgeSource, KnowledgeTelemetryCount,
    KnowledgeTelemetrySummary, ProjectSnapshot, RetentionPolicy, RetrievalSemanticState,
    RetrievalTelemetryDraft, RetrievalTelemetryRecord, RootCause, SearchRequest, SearchResponse,
    SearchScope, SemanticBackendStatus, SemanticScorer, analytics_sharing_enabled,
    derive_retrieval_telemetry_draft, semantic_backend_status, summarize_knowledge_telemetry,
};
pub use impkeeper_storage::{
    ActionOutput, ActionOutputDraft, COMPRESSION_SIGNAL_SCHEMA_REASON, CompressionSaturation,
    CompressionSignal, CompressionSignalDraft, MAX_ACTIVE_COMPRESSION_SIGNALS,
    MAX_COMPRESSION_SIGNALS_PER_TASK, SaturationScope,
};
pub use impkeeper_storage::{
    ActiveHealthConfig, ActiveHealthConfigDraft, ActiveHealthProbe, AttemptMode, BreakerState,
    CircuitBreakerRecord, ContextEntry, ContextEntryDraft, ContextSnapshotDraft, CostEvidenceDraft,
    CostEvidenceRecord, CostEvidenceSummary, CurrencyCostTotals, DecisionExclusion,
    DecisionExclusionDraft, DelegationJoin, DelegationReceipt, DelegationSlot, DelegationState,
    EMERGENCY_ACTIVE_LABEL, EMERGENCY_NOT_RELEASED_LABEL, EMERGENCY_SCHEMA_REASON,
    EmergencyInterruptedTask, EmergencyStopHistoryEntry, EmergencyStopReport, EmergencyStopState,
    EmergencyTaskRef, EmergencyTriggerRef, EmergencyUncertainEffect, EtaAgentHint, EtaBoundDraft,
    EtaScope, EtaSource, EtaStage, EtaValue, FailoverActionDraft, FailoverApplication,
    FailoverAppliedAction, FailoverApplyDraft, FailoverContextBuildDraft, FailoverDecision,
    FailoverDecisionDraft, FailoverHandoverDraft, HEALTH_CLOCK_SCHEMA_REASON, HandoverDraft,
    HandoverKind, HandoverOutcome, LabelCount, LinkedCheckpoint, LoopEvidence, LoopStop,
    LoopTrigger, MAX_AGENT_ESTIMATE_SECONDS, MAX_BREAKER_CONSECUTIVE_FAILURES, MAX_CONTEXT_ENTRIES,
    MAX_CONTEXT_ENTRY_CHARS, MAX_CONTEXT_ENTRY_KIND_CHARS, MAX_EMERGENCY_ACTOR_CHARS,
    MAX_EMERGENCY_HISTORY, MAX_EMERGENCY_REPORT_ROWS, MAX_EMERGENCY_SELECTION,
    MAX_ETA_BOUND_SECONDS, MAX_ETA_HISTORY, MAX_HANDOVER_ACTOR_CHARS, MAX_HANDOVER_LIST,
    MAX_HANDOVER_NOTE_CHARS, MAX_HANDOVER_ROUTE_CHARS, MAX_HANDOVER_SESSION_CHARS,
    MAX_LOSS_NOTE_CHARS, MAX_LOSS_NOTES, MAX_QUOTA_LIST, MAX_QUOTA_SCOPE_REF_CHARS, MissedPolicy,
    PersistentFaultRecord, PersistentFaultState, PricingSnapshotDraft, ProbeOutcome,
    QUOTA_FAILOVER_SCHEMA_REASON, QuotaLineDraft, QuotaReservationLine, QuotaReserveDraft,
    QuotaSnapshot, QuotaSnapshotDraft, QuotaWaitDraft, RESOURCE_ARBITRATION_SCHEMA_REASON,
    ResourceAcquireOutcome, ResourceAcquireRequest, ResourceKind, ResourceLease, ResourceLeaseMode,
    ResourceLeaseState, ResourceReleaseRequest, ResourceRenewRequest,
    SESSION_HANDOVER_SCHEMA_REASON, SteerUpdate, SteeringRecord, StepKind, StepOutcome,
    StepOutcomeInput, StepOutcomeResult, StrategyChange, StrategyChangeRequest, TaskAttempt,
    TaskContextSnapshot, TaskHandover, TokenLabelTotals, TriggerControl, TriggerDefinition,
    TriggerDraft, TriggerFiring, TriggerKind, TriggerOutcome, TriggerPlan, TriggerPlanOutcome,
    TriggerState, TriggerUpdateRequest, WriteCandidate, WriteCandidateInput, WriteConflict,
    WriteConflictState, protected_context_floor, validate_eta_model,
};
pub use impkeeper_storage::{
    AggregateExportOutcome, AggregateExportRequest, AggregateLayerCount, BoundarySettingsDraft,
    BoundarySettingsRecord, ExperienceDecayOutcome, ExperienceVerification, ExportAuditRow,
    FreshnessOutcome, GlobalPromotionResolution, IndexScopeState, IndexSnapshotOutcome,
    KNOWLEDGE_SCHEMA_REASON, KnowledgeDeletion, KnowledgeRecordDraft, KnowledgeReviewResolution,
    MAX_INDEX_SCOPES, PreferenceCapture, PreferenceCaptureOutcome, PreferenceRow,
    ProjectDeletionOutcome, ProjectExportOutcome, PromotionOutcome, PromotionRequestRow,
    PruneOutcome, QuarantinedRecord, RebuildOutcome, RetentionPolicyDraft, RetentionPolicyRecord,
    RetentionPurgeOutcome, ReviewOutcome, ReviewRequestRow, TelemetryPruneDraft,
    TelemetryPruneOutcome,
};
pub use impkeeper_storage::{
    ArtifactAvailability, ArtifactComparison, ArtifactDiagnostics, ArtifactField, ArtifactRange,
    CONTEXT_CACHE_SCHEMA_REASON, CONTEXT_ENGINE_SCHEMA_REASON, CONTEXT_PROFILE_SCHEMA_REASON,
    CacheObservation, CacheObservationDraft, CompressionRequestDraft, CompressionResult,
    ContextArtifact, ContextArtifactDraft, ContextContinuation, ContextHandoverDraft,
    ContextHandoverOutcome, ContextInspector, ContextInspectorDraft, ContextProfileDraft,
    ContextProfileRecord, ContextRotation, HOST_AUTHORITY_KINDS, InspectorCacheSummary,
    InspectorCompositionEntry, InspectorRotationReason, InspectorSavings, InspectorSection,
    InspectorSectionDraft, InspectorUsage, ResolvedContextProfile, RetrievedArtifact,
    RotationDraft, SEMANTIC_KIND_PREFIX, context_stable_prefix_sha256, parse_rotation_reason,
    rotation_reason_allowed,
};
pub use impkeeper_storage::{
    DEFAULT_STAGNATION_WINDOW, DRIFT_SCHEMA_REASON, DRIFT_STOP_REASON, DriftFinding, DriftKind,
    GoalContract, GoalContractDraft, MAX_DRIFT_FINDINGS, MAX_PROGRESS_REPORTS_PER_ATTEMPT,
    ProgressOutcome, ProgressReport, ProgressReportInput, ProgressReportResult,
    STAGNATION_ESCALATED_REASON, STAGNATION_ESCALATION_STOPS, STAGNATION_STOP_REASON,
    StagnationStop,
};
pub use impkeeper_storage::{
    EXTENSION_SCHEMA_REASON, ExtensionActivationRecord, ExtensionActivationRequest,
    ExtensionAuditRecord, ExtensionBlockOutcome, ExtensionBlockRecord, ExtensionBlockRequest,
    ExtensionCacheEntryRecord, ExtensionCacheOutcome, ExtensionDeletionOutcome,
    ExtensionInstallOutcome, ExtensionInstallRecord, ExtensionInstallRequest,
    ExtensionInstructions, ExtensionKey, ExtensionLockEntryOutcome, ExtensionLockRevisionRecord,
    ExtensionLockWriteOutcome, ExtensionLockfileRequest, ExtensionMcpAccessRequest,
    ExtensionMcpCallCompletion, ExtensionMcpCallRecord, ExtensionMcpCallRequest,
    ExtensionMcpHealthCompletion, ExtensionMcpHealthRecord, ExtensionMcpPlan,
    ExtensionMcpRegisterRequest, ExtensionMcpServerRecord, ExtensionProjectDeletion,
    ExtensionReproduceOutcome, ExtensionReproduceRequest, ExtensionReviewRecord,
    ExtensionReviewRequest, ExtensionRollbackOutcome, ExtensionRollbackRequest,
    ExtensionScopeChange, ExtensionUpdateCheckOutcome, ExtensionUpdateCheckRequest,
    ExtensionUpdateNotificationRecord, ExtensionUpdatePreview, ExtensionUpdatePreviewRequest,
    ExtensionWorkerCompletion, ExtensionWorkerPlan, ExtensionWorkerRequest,
    ExtensionWorkerRunRecord, InstallTarget, MAX_EXTENSION_LIST, ScopedExtensionRetrieval,
    WorkerInput,
};
pub use route_policy::{
    PinChangeApproval, ResolvedRouteScope, RouteExplanationRequest, RouteScopeResolveDraft,
    pin_change_approval_scope,
};
pub use runner::{
    MAX_GOAL_CHARS, RUNNER_CONTRACT_VERSION, RUNNER_LOOPBACK_ACCOUNT, RunnerError, RunnerFailover,
    RunnerFailoverRoute, RunnerOutcome, RunnerProviderAuth, RunnerRequest, RunnerRoute,
    run_next_task, validate_request,
};

pub use file_changes::{FILE_CHANGE_OPERATION, FileChangePreview, FileEdit};
pub use impkeeper_storage::LeaseProof;
pub use impkeeper_storage::{
    FileChange, FileChangeKind, FileChangeScope, FileChangeState, MAX_FILE_CHANGE_BYTES,
    NewFileChange,
};
pub use impkeeper_storage::{ForkRequest, TaskFork};

pub const CHECKPOINT_SCHEMA_VERSION: u32 = 1;

pub struct LinkedCheckpointRequest<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_task_version: u32,
    pub draft: &'a CheckpointDraft,
    pub slots: &'a [&'a str],
}

const MAX_TEXT_CHARS: usize = 512;
const MAX_ITEM_CHARS: usize = 256;
const MAX_LIST_ITEMS: usize = 16;
const MAX_TOKEN_CHARS: usize = 128;

#[derive(Debug, Error)]
pub enum OrchestratorError {
    #[error("storage error: {0}")]
    Storage(#[from] StorageError),
    #[error("invalid checkpoint: {0}")]
    InvalidCheckpoint(&'static str),
    #[error("schema version mismatch: found {found}, expected {expected}")]
    SchemaMismatch { found: i64, expected: u32 },
    #[error("approval error: {0}")]
    Approval(#[from] ApprovalError),
    #[error("authority denied: {0}")]
    Authority(&'static str),
    #[error("reconciliation required")]
    ReconciliationRequired,
    #[error("failover rejected: {0}")]
    Failover(&'static str),
}

impl OrchestratorError {
    /// Fixed label exported to fixtures and callers; no free-form text leaks
    /// across the boundary.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Storage(StorageError::InvalidTaskTransition { .. }) => "invalid_transition",
            Self::Storage(StorageError::VersionConflict { .. }) => "version_conflict",
            Self::Storage(StorageError::StaleLease { .. }) => "stale_lease",
            Self::Storage(StorageError::LeaseExpired { .. }) => "lease_expired",
            Self::Storage(StorageError::LeaseNotFound { .. }) => "lease_not_found",
            Self::Storage(StorageError::LeaseActive { .. }) => "lease_active",
            Self::Storage(StorageError::MissingCheckpoint { .. }) => "missing_checkpoint",
            Self::Storage(StorageError::SettingsUnchanged { .. }) => "settings_unchanged",
            Self::Storage(StorageError::TaskNotFound { .. }) => "task_not_found",
            Self::Storage(StorageError::ProjectMismatch { .. }) => "project_mismatch",
            Self::Storage(StorageError::InvalidInput(reason)) if reason == "file_change_schema" => {
                "file_change_schema"
            }
            Self::Storage(StorageError::InvalidInput(_)) => "invalid_input",
            Self::Storage(StorageError::InvalidSteer(_)) => "invalid_steer",
            Self::Storage(StorageError::DelegationConflict) => "delegation_conflict",
            Self::Storage(StorageError::DelegationNotFound) => "delegation_not_found",
            Self::Storage(StorageError::DelegationDepth) => "delegation_depth",
            Self::Storage(StorageError::DelegationFence) => "delegation_fence",
            Self::Storage(StorageError::DelegationJoinBlocked { .. }) => "delegation_join_blocked",
            Self::Storage(StorageError::Conflict(reason)) => reason,
            Self::Storage(StorageError::ConflictReviewBlocked { .. }) => "conflict_review_required",
            Self::Storage(StorageError::Loop(reason)) => reason,
            Self::Storage(StorageError::Drift(reason)) => reason,
            Self::Storage(StorageError::Trigger(reason)) => reason,
            Self::Storage(StorageError::FileChange(reason)) => reason,
            Self::Storage(StorageError::Emergency(reason)) => reason,
            Self::Storage(StorageError::SetupIncomplete) => "setup.incomplete",
            Self::Storage(StorageError::Resource(reason)) => reason,
            Self::Storage(StorageError::Impact(reason)) => reason,
            Self::Storage(StorageError::Handover(reason)) => reason,
            Self::Storage(StorageError::Quota(reason)) => reason,
            Self::Storage(StorageError::RoutePolicy(reason)) => reason,
            Self::Storage(StorageError::Context(reason)) => reason,
            Self::Storage(StorageError::Knowledge(reason)) => reason,
            Self::Storage(StorageError::Extension(reason)) => reason,
            Self::Storage(StorageError::Activity(reason)) => reason,
            Self::Storage(StorageError::Eta(reason)) => reason,
            Self::Storage(StorageError::TriggerVersionConflict { .. }) => "version_conflict",
            Self::Storage(StorageError::Redaction(_)) => "redaction_failed",
            Self::Storage(StorageError::JournalConflict { .. }) => "journal_conflict",
            Self::Storage(_) => "storage_error",
            Self::InvalidCheckpoint(_) => "invalid_checkpoint",
            Self::SchemaMismatch { .. } => "schema_mismatch",
            Self::Approval(_) => "approval_error",
            Self::Authority(label) => label,
            Self::ReconciliationRequired => "reconciliation_required",
            Self::Failover(label) => label,
        }
    }
}

impl From<serde_json::Error> for OrchestratorError {
    fn from(error: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(error))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointArtifact {
    pub reference: String,
    pub integrity: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointUsage {
    pub estimated_tokens: u64,
    pub estimated_cost_micros_eur: u64,
}

/// Optional bounded structured agent ETA hint accepted only inside a
/// checkpoint. It is stored as an inspector-only `agent estimate` hint with its
/// model and attempt reference and never becomes the primary ETA value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentEstimate {
    pub remaining_seconds: u64,
    pub model: String,
}

/// Versioned checkpoint evidence. The struct deliberately offers no field for
/// credentials, grants or private reasoning, and unknown fields are rejected
/// at every level; a checkpoint never carries authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointDraft {
    pub step: i64,
    pub goal: String,
    pub progress: Vec<String>,
    pub remaining_work: Vec<String>,
    pub decisions: Vec<String>,
    pub dependencies: Vec<String>,
    pub artifacts: Vec<CheckpointArtifact>,
    pub verification: Vec<String>,
    pub usage: CheckpointUsage,
    pub pending_approvals: Vec<String>,
    pub external_effects: Vec<String>,
    pub next_step: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_estimate: Option<AgentEstimate>,
}

impl CheckpointDraft {
    pub fn minimal(step: i64, goal: &str, next_step: &str) -> Self {
        Self {
            step,
            goal: goal.to_string(),
            progress: Vec::new(),
            remaining_work: Vec::new(),
            decisions: Vec::new(),
            dependencies: Vec::new(),
            artifacts: Vec::new(),
            verification: Vec::new(),
            usage: CheckpointUsage::default(),
            pending_approvals: Vec::new(),
            external_effects: Vec::new(),
            next_step: next_step.to_string(),
            agent_estimate: None,
        }
    }
}

/// Trusted task facts checked on restart before a task may resume. Authority
/// references (approvals, grants, credentials) are evaluated separately
/// against the WP02 stores when a `RecoveryAuthority` context is supplied.
/// Missing facts fail closed (`revalidation_missing`); a timer never grants
/// authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRevalidation {
    pub deadline_unix: Option<i64>,
    pub budget_remaining: Option<u64>,
    pub provider_available: bool,
    pub dependencies_met: bool,
}

impl TaskRevalidation {
    pub fn all_clear() -> Self {
        Self {
            deadline_unix: None,
            budget_remaining: None,
            provider_available: true,
            dependencies_met: true,
        }
    }

    /// Fixed check order for the trusted facts: deadline, budget, provider,
    /// dependency. Authority references are checked before provider and
    /// dependency by the recovery pass.
    pub fn block_reason(&self, now: i64) -> Option<&'static str> {
        if matches!(self.deadline_unix, Some(deadline) if now >= deadline) {
            return Some("deadline_expired");
        }
        if self.budget_remaining == Some(0) {
            return Some("budget_exhausted");
        }
        if !self.provider_available {
            return Some("provider_unavailable");
        }
        if !self.dependencies_met {
            return Some("dependency_unmet");
        }
        None
    }
}

/// Authority references a trusted caller associates with one task. Only ids
/// are stored; the actual approval, grant and credential state lives in the
/// WP02 stores and is never copied into checkpoints.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskAuthorityRefs {
    pub approval_ids: Vec<String>,
    pub grant_ids: Vec<String>,
    pub credential_id: Option<String>,
}

pub struct AuthorityStores<'a> {
    pub approvals: &'a ApprovalStore,
    pub broker: &'a Broker,
}

pub struct RecoveryAuthority<'a> {
    pub stores: AuthorityStores<'a>,
    pub refs: &'a HashMap<String, TaskAuthorityRefs>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FinishRequest<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_version: u32,
    pub proof: LeaseProof<'a>,
    pub outcome: FinishOutcome<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResumedTask {
    pub task_id: String,
    pub status: TaskStatus,
    pub reason: String,
    pub attempt: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockedTask {
    pub task_id: String,
    pub status: TaskStatus,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecoveryReport {
    pub schema_version: i64,
    pub resumed: Vec<ResumedTask>,
    pub blocked: Vec<BlockedTask>,
    pub terminal_skipped: usize,
}

/// Fixed outcome of a targeted single-task waiting wake-up. `Refused` carries
/// the task after any persisted block and the fixed refusal label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitingResume {
    Requeued(Task),
    Refused { task: Task, label: String },
}

pub struct Orchestrator {
    db: Database,
    /// Trusted host policy; only its impact budgets are read by the runner.
    host_policy: PolicyEngine,
}

impl Orchestrator {
    pub fn open(
        path: impl AsRef<Path>,
        clock: &dyn Clock,
        random: &mut dyn RandomSource,
    ) -> Result<Self, OrchestratorError> {
        Ok(Self {
            db: Database::open_migrated(path, clock, random)?,
            host_policy: PolicyEngine::new(),
        })
    }

    pub fn from_database(db: Database) -> Self {
        Self {
            db,
            host_policy: PolicyEngine::new(),
        }
    }

    /// Sets the trusted host policy. A project with a configured
    /// `impact_budget` gets its runner tool admitted before dispatch.
    pub fn set_host_policy(&mut self, policy: PolicyEngine) {
        self.host_policy = policy;
    }

    pub fn database(&self) -> &Database {
        &self.db
    }

    pub fn database_mut(&mut self) -> &mut Database {
        &mut self.db
    }

    pub fn claim_next(
        &mut self,
        project_id: &str,
        owner: &str,
        lease_seconds: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Option<ClaimedTask>, OrchestratorError> {
        Ok(self
            .db
            .claim_next_task(project_id, owner, lease_seconds, clock, redactor)?)
    }

    /// Claims the queue head only while `task_id` is still `queued`.
    pub fn claim_next_if_queued(
        &mut self,
        project_id: &str,
        task_id: &str,
        owner: &str,
        lease_seconds: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Option<ClaimedTask>, OrchestratorError> {
        Ok(self.db.claim_next_task_if_queued(
            project_id,
            task_id,
            owner,
            lease_seconds,
            clock,
            redactor,
        )?)
    }

    pub fn heartbeat(
        &mut self,
        project_id: &str,
        task_id: &str,
        proof: LeaseProof<'_>,
        lease_seconds: u32,
        clock: &dyn Clock,
    ) -> Result<TaskLease, OrchestratorError> {
        Ok(self
            .db
            .heartbeat_lease(project_id, task_id, proof, lease_seconds, clock)?)
    }

    pub fn checkpoint(
        &mut self,
        project_id: &str,
        task_id: &str,
        draft: &CheckpointDraft,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CheckpointVersion, OrchestratorError> {
        validate_checkpoint(draft)?;
        let state = checkpoint_state(draft)?;
        self.db
            .save_checkpoint(project_id, task_id, draft.step, &state, clock, redactor)?;
        self.db
            .latest_checkpoint_version(project_id, task_id)?
            .ok_or(OrchestratorError::InvalidCheckpoint("not_persisted"))
    }

    pub fn checkpoint_with_evidence(
        &mut self,
        request: LinkedCheckpointRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CheckpointVersion, OrchestratorError> {
        validate_checkpoint(request.draft)?;
        let state = checkpoint_state(request.draft)?;
        Ok(self.db.save_checkpoint_with_evidence(
            CheckpointEvidenceRequest {
                project_id: request.project_id,
                task_id: request.task_id,
                expected_task_version: request.expected_task_version,
                step: request.draft.step,
                state: &state,
                slots: request.slots,
            },
            clock,
            redactor,
        )?)
    }

    pub fn read_checkpoint_with_evidence(
        &self,
        project_id: &str,
        task_id: &str,
        version: u32,
    ) -> Result<Option<LinkedCheckpoint>, OrchestratorError> {
        Ok(self
            .db
            .checkpoint_with_evidence(project_id, task_id, version)?)
    }

    pub fn list_delegation_receipts(
        &self,
        project_id: &str,
        task_id: &str,
        slot: &str,
    ) -> Result<Vec<DelegationReceipt>, OrchestratorError> {
        Ok(self
            .db
            .list_delegation_receipts(project_id, task_id, slot)?)
    }

    /// Pause checkpoints at a safe point before leaving execution states. The
    /// checkpoint, its event, the status transition and lease release commit
    /// in one transaction.
    pub fn pause(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        draft: &CheckpointDraft,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(CheckpointVersion, Task), OrchestratorError> {
        validate_checkpoint(draft)?;
        let state = checkpoint_state(draft)?;
        Ok(self.db.pause_task_with_checkpoint(
            project_id,
            task_id,
            expected_version,
            draft.step,
            &state,
            clock,
            redactor,
        )?)
    }

    pub fn stop(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        draft: Option<&CheckpointDraft>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        match draft {
            Some(draft) => {
                validate_checkpoint(draft)?;
                let state = checkpoint_state(draft)?;
                let (_checkpoint, task) = self.db.stop_task_with_checkpoint(
                    project_id,
                    task_id,
                    expected_version,
                    draft.step,
                    &state,
                    clock,
                    redactor,
                )?;
                Ok(task)
            }
            None => {
                Ok(self
                    .db
                    .stop_task(project_id, task_id, expected_version, clock, redactor)?)
            }
        }
    }

    pub fn cancel(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self
            .db
            .cancel_task(project_id, task_id, expected_version, clock, redactor)?)
    }

    pub fn resume(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self
            .db
            .resume_task(project_id, task_id, expected_version, clock, redactor)?)
    }

    pub fn retry(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        settings: Option<&Value>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self.db.retry_task(
            project_id,
            task_id,
            expected_version,
            settings,
            clock,
            redactor,
        )?)
    }

    pub fn retry_later(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        next_eligible_at: Option<i64>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self.db.retry_later(
            project_id,
            task_id,
            expected_version,
            next_eligible_at,
            clock,
            redactor,
        )?)
    }

    /// Records versioned steering and invalidates only affected approvals.
    /// When an approval store is supplied, existing listed approvals are
    /// withdrawn there as well; unaffected approvals stay untouched.
    #[allow(clippy::too_many_arguments)]
    pub fn steer(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        update: &SteerUpdate,
        approvals: Option<&ApprovalStore>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(SteeringRecord, Task), OrchestratorError> {
        let (record, task) = self.db.steer_task(
            project_id,
            task_id,
            expected_version,
            update,
            clock,
            redactor,
        )?;
        if let Some(store) = approvals {
            for id in &update.invalidated_approvals {
                if store.get(id).is_some() {
                    store.withdraw(id)?;
                }
            }
        }
        Ok((record, task))
    }

    pub fn restart(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        settings: &Value,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self.db.restart_task(
            project_id,
            task_id,
            expected_version,
            settings,
            clock,
            redactor,
        )?)
    }

    pub fn finish(
        &mut self,
        request: &FinishRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self.db.finish_task(
            request.project_id,
            request.task_id,
            request.expected_version,
            request.proof,
            request.outcome,
            clock,
            redactor,
        )?)
    }

    pub fn wait(
        &mut self,
        request: &WaitRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self.db.mark_waiting(request, clock, redactor)?)
    }

    /// Lease-fenced waiting transition: validates the current lease owner,
    /// epoch and expiry inside the same transaction as the waiting transition.
    pub fn wait_fenced(
        &mut self,
        request: &WaitRequest<'_>,
        proof: impkeeper_storage::LeaseProof<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self
            .db
            .mark_waiting_fenced(request, proof, clock, redactor)?)
    }

    pub fn block(
        &mut self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        reason: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        Ok(self.db.block_task(
            project_id,
            task_id,
            expected_version,
            reason,
            clock,
            redactor,
        )?)
    }

    pub fn list_delegations(
        &self,
        project_id: &str,
        task_id: &str,
        clock: &dyn Clock,
    ) -> Result<Vec<DelegationSlot>, OrchestratorError> {
        Ok(self.db.list_delegations(project_id, task_id, clock)?)
    }

    pub fn list_interrupted_delegations(
        &self,
        project_id: &str,
        clock: &dyn Clock,
    ) -> Result<Vec<DelegationSlot>, OrchestratorError> {
        Ok(self.db.list_interrupted_delegations(project_id, clock)?)
    }

    pub fn delegation_join(
        &self,
        project_id: &str,
        task_id: &str,
        clock: &dyn Clock,
    ) -> Result<DelegationJoin, OrchestratorError> {
        Ok(self.db.delegation_join(project_id, task_id, clock)?)
    }

    /// Trusted host reconciliation for a started slot whose original fence is
    /// gone. It records a fixed host-verified outcome and never replays work.
    pub fn reconcile_delegation(
        &mut self,
        project_id: &str,
        task_id: &str,
        slot: &str,
        state: DelegationState,
        clock: &dyn Clock,
    ) -> Result<DelegationSlot, OrchestratorError> {
        Ok(self
            .db
            .reconcile_delegation(project_id, task_id, slot, state, clock)?)
    }

    /// Single-task waiting wake-up: the single-task equivalent of the restart
    /// recovery waiting branch, sharing its guard order, labels and block
    /// persistence through one helper. Never dispatches a tool or model call
    /// and never reads back an external effect.
    #[allow(clippy::too_many_arguments)]
    pub fn resume_waiting_task(
        &mut self,
        project_id: &str,
        task_id: &str,
        check: Option<&TaskRevalidation>,
        authority: Option<&RecoveryAuthority<'_>>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<WaitingResume, OrchestratorError> {
        let schema_version = self.db.schema_version()?;
        if schema_version != i64::from(DB_SCHEMA_VERSION) {
            return Err(OrchestratorError::SchemaMismatch {
                found: schema_version,
                expected: DB_SCHEMA_VERSION,
            });
        }
        let task = self.db.get_task(project_id, task_id)?;
        if self.db.emergency_stop_state()?.active {
            return Ok(WaitingResume::Refused {
                task,
                label: "emergency_stop_active".to_string(),
            });
        }
        if let Some(label) = self.db.emergency_stop_task_gate(project_id, task_id)? {
            return Ok(WaitingResume::Refused {
                task,
                label: label.to_string(),
            });
        }
        if task.status != TaskStatus::Reconciling
            && self.db.has_uncertain_journal(project_id, task_id)?
        {
            let task = self.db.require_reconciliation(
                project_id,
                task_id,
                task.version,
                "reconciliation_required",
                clock,
                redactor,
            )?;
            return Ok(WaitingResume::Refused {
                task,
                label: "reconciliation_required".to_string(),
            });
        }
        if task.status != TaskStatus::Reconciling
            && let Some(reason) = self.db.stagnation_recovery_block(&task)?
        {
            return Ok(WaitingResume::Refused {
                task,
                label: reason.to_string(),
            });
        }
        if task.status != TaskStatus::Waiting {
            return Ok(WaitingResume::Refused {
                task,
                label: "not_waiting".to_string(),
            });
        }
        let now = clock.now_unix_seconds();
        let mut receiver = NoReadBackReceiver;
        self.wake_waiting_task(task, check, authority, &mut receiver, now, clock, redactor)
    }

    /// Shared waiting wake-up used by the restart-recovery pass and the
    /// public single-task wake-up: schedule check, durable gates, journal
    /// reconciliation with the caller's receiver and `requeue_waiting`.
    #[allow(clippy::too_many_arguments)]
    fn wake_waiting_task(
        &mut self,
        task: Task,
        check: Option<&TaskRevalidation>,
        authority: Option<&RecoveryAuthority<'_>>,
        receiver: &mut dyn EffectReceiver,
        now: i64,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<WaitingResume, OrchestratorError> {
        let wait_label = match task.wait_reason.as_deref() {
            Some(text) if text.parse::<WaitReason>().is_ok() => format!("waiting_{text}"),
            _ => "waiting".to_string(),
        };
        if task.resume_policy == ResumePolicy::Manual {
            return Ok(WaitingResume::Refused {
                task,
                label: wait_label,
            });
        }
        if task.next_eligible_at.is_some_and(|eligible| eligible > now) {
            return Ok(WaitingResume::Refused {
                task,
                label: "waiting_not_due".to_string(),
            });
        }
        let project_id = task.project_id.clone();
        let task_id = task.task_id.clone();
        let version = task.version;
        if let Some(reason) = self
            .db
            .delegation_join(&project_id, &task_id, clock)?
            .block_reason()
        {
            return self.block_waiting(&project_id, &task_id, version, reason, clock, redactor);
        }
        if self.db.has_open_conflict(&project_id, &task_id)?
            && !self.db.pending_conflict_promotion(&project_id, &task_id)?
        {
            return self.block_waiting(
                &project_id,
                &task_id,
                version,
                "conflict_review_required",
                clock,
                redactor,
            );
        }
        let Some(revalidation) = check else {
            return self.block_waiting(
                &project_id,
                &task_id,
                version,
                "revalidation_missing",
                clock,
                redactor,
            );
        };
        if authority.is_none()
            && matches!(
                task.wait_reason.as_deref(),
                Some("approval") | Some("credential")
            )
        {
            return self.block_waiting(
                &project_id,
                &task_id,
                version,
                "authority_missing",
                clock,
                redactor,
            );
        }
        if matches!(revalidation.deadline_unix, Some(deadline) if now >= deadline) {
            return self.block_waiting(
                &project_id,
                &task_id,
                version,
                "deadline_expired",
                clock,
                redactor,
            );
        }
        if revalidation.budget_remaining == Some(0) {
            return self.block_waiting(
                &project_id,
                &task_id,
                version,
                "budget_exhausted",
                clock,
                redactor,
            );
        }
        if let Some(authority) = authority
            && let Some(reason) = self.authority_block_reason(&project_id, &task, authority, now)?
        {
            return self.block_waiting(&project_id, &task_id, version, reason, clock, redactor);
        }
        if !revalidation.provider_available {
            return self.block_waiting(
                &project_id,
                &task_id,
                version,
                "provider_unavailable",
                clock,
                redactor,
            );
        }
        if !revalidation.dependencies_met {
            return self.block_waiting(
                &project_id,
                &task_id,
                version,
                "dependency_unmet",
                clock,
                redactor,
            );
        }
        let outcomes = self
            .db
            .recover_task(&project_id, &task_id, receiver, clock, redactor)?;
        let uncertain = outcomes.iter().any(|outcome| {
            matches!(
                outcome,
                RecoveryOutcome::MarkedUncertain { .. } | RecoveryOutcome::SkippedUncertain { .. }
            )
        });
        let task = self.db.get_task(&project_id, &task_id)?;
        if uncertain || task.status == TaskStatus::Reconciling {
            let task = if task.status != TaskStatus::Reconciling {
                self.db.require_reconciliation(
                    &project_id,
                    &task_id,
                    task.version,
                    "reconciliation_required",
                    clock,
                    redactor,
                )?
            } else {
                task
            };
            return Ok(WaitingResume::Refused {
                task,
                label: "reconciliation_required".to_string(),
            });
        }
        if self.db.has_open_conflict(&project_id, &task_id)? {
            return self.block_waiting(
                &project_id,
                &task_id,
                task.version,
                "conflict_review_required",
                clock,
                redactor,
            );
        }
        match self
            .db
            .requeue_waiting(&project_id, &task_id, task.version, clock, redactor)
        {
            Ok(queued) => Ok(WaitingResume::Requeued(queued)),
            Err(StorageError::MissingCheckpoint { .. }) => self.block_waiting(
                &project_id,
                &task_id,
                task.version,
                "missing_checkpoint",
                clock,
                redactor,
            ),
            Err(error) => Err(error.into()),
        }
    }

    fn block_waiting(
        &mut self,
        project_id: &str,
        task_id: &str,
        version: u32,
        reason: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<WaitingResume, OrchestratorError> {
        let blocked_task = self
            .db
            .block_task(project_id, task_id, version, reason, clock, redactor)?;
        Ok(WaitingResume::Refused {
            task: blocked_task,
            label: reason.to_string(),
        })
    }

    /// Restart recovery pass: validates the schema version, reclaims only
    /// expired or missing leases, reconciles journaled effects before any
    /// replay, evaluates WP02 authority refs and resumes only eligible work.
    /// Paused, stopped, cancelled, blocked, reconciling and active leased
    /// tasks stay blocked; due `waiting` tasks resume only with resume policy
    /// `auto`, a retained checkpoint and clear revalidation.
    #[allow(clippy::too_many_arguments)]
    pub fn recover(
        &mut self,
        project_id: &str,
        receiver: &mut dyn EffectReceiver,
        checks: &HashMap<String, TaskRevalidation>,
        authority: Option<&RecoveryAuthority<'_>>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<RecoveryReport, OrchestratorError> {
        let schema_version = self.db.schema_version()?;
        if schema_version != i64::from(DB_SCHEMA_VERSION) {
            return Err(OrchestratorError::SchemaMismatch {
                found: schema_version,
                expected: DB_SCHEMA_VERSION,
            });
        }
        let now = clock.now_unix_seconds();
        let mut report = RecoveryReport {
            schema_version,
            resumed: Vec::new(),
            blocked: Vec::new(),
            terminal_skipped: 0,
        };
        let tasks = self.db.list_tasks(project_id)?;
        // A durable active emergency stop blocks every candidate without
        // mutating any task, lease, journal or version.
        if self.db.emergency_stop_state()?.active {
            for task in tasks {
                if task.status.is_terminal() {
                    report.terminal_skipped += 1;
                } else {
                    report.blocked.push(blocked(&task, "emergency_stop_active"));
                }
            }
            return Ok(report);
        }
        for task in tasks {
            if task.status.is_terminal() {
                report.terminal_skipped += 1;
                continue;
            }
            // Halted tasks not selected by an owner release stay blocked
            // without mutation until selected or individually controlled.
            if let Some(label) = self
                .db
                .emergency_stop_task_gate(project_id, &task.task_id)?
            {
                report.blocked.push(blocked(&task, label));
                continue;
            }
            // Fail closed: an uncertain effect blocks every non-terminal
            // status, even ones that would otherwise never be auto-resumed.
            if self.db.has_uncertain_journal(project_id, &task.task_id)?
                && task.status != TaskStatus::Reconciling
            {
                let reconciled = self.db.require_reconciliation(
                    project_id,
                    &task.task_id,
                    task.version,
                    "reconciliation_required",
                    clock,
                    redactor,
                )?;
                report
                    .blocked
                    .push(blocked(&reconciled, "reconciliation_required"));
                continue;
            }
            // Reconciling (including an already-fenced uncertain journal)
            // still takes precedence. Otherwise consult durable stop evidence
            // before classifying a task as waiting, reclaimable or runnable.
            if task.status != TaskStatus::Reconciling
                && let Some(reason) = self.db.stagnation_recovery_block(&task)?
            {
                report.blocked.push(blocked(&task, reason));
                continue;
            }
            let (resume_reason, task, reclaim) = match task.status {
                TaskStatus::Draft => {
                    report.blocked.push(blocked(&task, "draft"));
                    continue;
                }
                TaskStatus::Paused => {
                    report.blocked.push(blocked(&task, "paused"));
                    continue;
                }
                TaskStatus::Stopped => {
                    report.blocked.push(blocked(&task, "stopped"));
                    continue;
                }
                TaskStatus::Blocked => {
                    let reason = match task.wait_reason.as_deref() {
                        Some(impkeeper_storage::LOOP_STOP_REASON) => {
                            impkeeper_storage::LOOP_STOP_REASON
                        }
                        Some(impkeeper_storage::DRIFT_STOP_REASON) => {
                            impkeeper_storage::DRIFT_STOP_REASON
                        }
                        _ => "blocked",
                    };
                    report.blocked.push(blocked(&task, reason));
                    continue;
                }
                TaskStatus::Reconciling => {
                    report
                        .blocked
                        .push(blocked(&task, "reconciliation_required"));
                    continue;
                }
                TaskStatus::WaitingForApproval => {
                    report.blocked.push(blocked(&task, "waiting_approval"));
                    continue;
                }
                TaskStatus::WaitingForQuota => {
                    report.blocked.push(blocked(&task, "waiting_quota"));
                    continue;
                }
                TaskStatus::Waiting => {
                    let check = checks.get(&task.task_id);
                    match self
                        .wake_waiting_task(task, check, authority, receiver, now, clock, redactor)?
                    {
                        WaitingResume::Requeued(queued) => {
                            report.resumed.push(ResumedTask {
                                task_id: queued.task_id,
                                status: queued.status,
                                reason: "waiting_due".to_string(),
                                attempt: queued.attempt,
                            });
                        }
                        WaitingResume::Refused { task, label } => {
                            report.blocked.push(blocked(&task, &label));
                        }
                    }
                    continue;
                }
                TaskStatus::Retrying => {
                    if task.next_eligible_at.is_some_and(|eligible| eligible > now) {
                        report.blocked.push(blocked(&task, "retry_not_due"));
                        continue;
                    }
                    ("retry_due".to_string(), task, false)
                }
                TaskStatus::Queued => ("queued".to_string(), task, false),
                TaskStatus::Planning | TaskStatus::Running | TaskStatus::Verifying => {
                    let lease = self.db.get_lease(project_id, &task.task_id)?;
                    if lease.as_ref().is_some_and(|lease| lease.expires_at > now) {
                        report.blocked.push(blocked(&task, "lease_active"));
                        continue;
                    }
                    ("stale_lease_reclaimed".to_string(), task, true)
                }
                TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled => {
                    unreachable!("terminal states are skipped above")
                }
            };
            // Required child slots that are interrupted or definitively failed
            // block the parent before lease reclaim, revalidation or replay.
            // Optional slots never block the parent, and no slot is settled or
            // replayed here; only explicit host reconciliation resolves one.
            if let Some(reason) = self
                .db
                .delegation_join(project_id, &task.task_id, clock)?
                .block_reason()
            {
                let blocked_task = self.db.block_task(
                    project_id,
                    &task.task_id,
                    task.version,
                    reason,
                    clock,
                    redactor,
                )?;
                report.blocked.push(blocked(&blocked_task, reason));
                continue;
            }
            if self.db.has_open_conflict(project_id, &task.task_id)?
                && !self
                    .db
                    .pending_conflict_promotion(project_id, &task.task_id)?
            {
                let blocked_task = self.db.block_task(
                    project_id,
                    &task.task_id,
                    task.version,
                    "conflict_review_required",
                    clock,
                    redactor,
                )?;
                report
                    .blocked
                    .push(blocked(&blocked_task, "conflict_review_required"));
                continue;
            }
            let task = if reclaim {
                self.db
                    .reclaim_stale_lease(project_id, &task.task_id, clock, redactor)?
            } else {
                task
            };
            let Some(revalidation) = checks.get(&task.task_id) else {
                let blocked_task = self.db.block_task(
                    project_id,
                    &task.task_id,
                    task.version,
                    "revalidation_missing",
                    clock,
                    redactor,
                )?;
                report
                    .blocked
                    .push(blocked(&blocked_task, "revalidation_missing"));
                continue;
            };
            if authority.is_none()
                && matches!(
                    task.wait_reason.as_deref(),
                    Some("approval") | Some("credential")
                )
            {
                let blocked_task = self.db.block_task(
                    project_id,
                    &task.task_id,
                    task.version,
                    "authority_missing",
                    clock,
                    redactor,
                )?;
                report
                    .blocked
                    .push(blocked(&blocked_task, "authority_missing"));
                continue;
            }
            if matches!(revalidation.deadline_unix, Some(deadline) if now >= deadline) {
                let blocked_task = self.db.block_task(
                    project_id,
                    &task.task_id,
                    task.version,
                    "deadline_expired",
                    clock,
                    redactor,
                )?;
                report
                    .blocked
                    .push(blocked(&blocked_task, "deadline_expired"));
                continue;
            }
            if revalidation.budget_remaining == Some(0) {
                let blocked_task = self.db.block_task(
                    project_id,
                    &task.task_id,
                    task.version,
                    "budget_exhausted",
                    clock,
                    redactor,
                )?;
                report
                    .blocked
                    .push(blocked(&blocked_task, "budget_exhausted"));
                continue;
            }
            if let Some(authority) = authority
                && let Some(reason) =
                    self.authority_block_reason(project_id, &task, authority, now)?
            {
                let blocked_task = self.db.block_task(
                    project_id,
                    &task.task_id,
                    task.version,
                    reason,
                    clock,
                    redactor,
                )?;
                report.blocked.push(blocked(&blocked_task, reason));
                continue;
            }
            if !revalidation.provider_available {
                let blocked_task = self.db.block_task(
                    project_id,
                    &task.task_id,
                    task.version,
                    "provider_unavailable",
                    clock,
                    redactor,
                )?;
                report
                    .blocked
                    .push(blocked(&blocked_task, "provider_unavailable"));
                continue;
            }
            if !revalidation.dependencies_met {
                let blocked_task = self.db.block_task(
                    project_id,
                    &task.task_id,
                    task.version,
                    "dependency_unmet",
                    clock,
                    redactor,
                )?;
                report
                    .blocked
                    .push(blocked(&blocked_task, "dependency_unmet"));
                continue;
            }
            // Journal reconciliation and any retry dispatch happen only after
            // all trusted facts and WP02 authority checks have passed.
            let outcomes =
                self.db
                    .recover_task(project_id, &task.task_id, receiver, clock, redactor)?;
            let uncertain = outcomes.iter().any(|outcome| {
                matches!(
                    outcome,
                    RecoveryOutcome::MarkedUncertain { .. }
                        | RecoveryOutcome::SkippedUncertain { .. }
                )
            });
            let task = self.db.get_task(project_id, &task.task_id)?;
            if uncertain || task.status == TaskStatus::Reconciling {
                let task = if task.status != TaskStatus::Reconciling {
                    self.db.require_reconciliation(
                        project_id,
                        &task.task_id,
                        task.version,
                        "reconciliation_required",
                        clock,
                        redactor,
                    )?
                } else {
                    task
                };
                report
                    .blocked
                    .push(blocked(&task, "reconciliation_required"));
                continue;
            }
            if self.db.has_open_conflict(project_id, &task.task_id)? {
                let blocked_task = self.db.block_task(
                    project_id,
                    &task.task_id,
                    task.version,
                    "conflict_review_required",
                    clock,
                    redactor,
                )?;
                report
                    .blocked
                    .push(blocked(&blocked_task, "conflict_review_required"));
                continue;
            }
            report.resumed.push(ResumedTask {
                task_id: task.task_id,
                status: task.status,
                reason: resume_reason,
                attempt: task.attempt,
            });
        }
        Ok(report)
    }

    fn authority_block_reason(
        &self,
        project_id: &str,
        task: &Task,
        authority: &RecoveryAuthority<'_>,
        now: i64,
    ) -> Result<Option<&'static str>, OrchestratorError> {
        let Some(refs) = authority.refs.get(&task.task_id) else {
            return Ok(Some("authority_missing"));
        };
        if task.wait_reason.as_deref() == Some("approval") && refs.approval_ids.is_empty() {
            return Ok(Some("approval_missing"));
        }
        if task.wait_reason.as_deref() == Some("credential") && refs.credential_id.is_none() {
            return Ok(Some("credential_unavailable"));
        }
        Ok(evaluate_authority(
            &self.db,
            &authority.stores,
            project_id,
            &task.task_id,
            refs,
            now,
        )?)
    }
}

/// Shared live WP02 authority evaluation used by restart recovery and durable
/// delegation dispatch. It is read-only: it never consumes grants or approvals
/// and never unlocks or decrypts a credential. Grants are checked in listed
/// order, then approvals (listed ids plus approvals referenced by checked
/// grants, respecting stored steering invalidations), then the credential
/// probe. The first failing fixed label is returned; `None` means clear.
pub(crate) fn evaluate_authority(
    db: &Database,
    stores: &AuthorityStores<'_>,
    project_id: &str,
    task_id: &str,
    refs: &TaskAuthorityRefs,
    now: i64,
) -> Result<Option<&'static str>, StorageError> {
    let watermark = db.emergency_authority_watermark_gate()?;
    let mut watermark_blocked = false;
    let Ok(grants) = stores.broker.list_grants() else {
        return Ok(Some("grant_denied"));
    };
    let mut grant_approval_ids = Vec::new();
    for grant_id in &refs.grant_ids {
        let Some(grant) = grants.iter().find(|grant| &grant.id == grant_id) else {
            return Ok(Some("grant_missing"));
        };
        if grant.project_id != project_id {
            return Ok(Some("grant_denied"));
        }
        if let Some(grant_task) = &grant.task_id
            && grant_task != task_id
        {
            return Ok(Some("grant_denied"));
        }
        if grant.revoked {
            return Ok(Some("grant_revoked"));
        }
        if grant.consumed {
            return Ok(Some("grant_consumed"));
        }
        if let Some(expires_at) = grant.expires_at
            && now >= expires_at
        {
            return Ok(Some("grant_expired"));
        }
        if let Some(activated_at) = watermark
            && grant.created_at <= activated_at
        {
            watermark_blocked = true;
        }
        if let Some(approval_id) = &grant.approval_id
            && !grant_approval_ids.contains(approval_id)
        {
            grant_approval_ids.push(approval_id.clone());
        }
    }
    let invalidated = db.invalidated_approvals(project_id, task_id)?;
    let mut approval_ids = refs.approval_ids.clone();
    for id in grant_approval_ids {
        if !approval_ids.contains(&id) {
            approval_ids.push(id);
        }
    }
    for approval_id in &approval_ids {
        if invalidated.contains(approval_id) {
            return Ok(Some("approval_invalidated"));
        }
        let Some(approval) = stores.approvals.get(approval_id) else {
            return Ok(Some("approval_missing"));
        };
        if approval.scope.project_id != project_id || approval.scope.task_id != task_id {
            return Ok(Some("approval_denied"));
        }
        let expired = approval
            .expires_at
            .is_some_and(|expires_at| now >= expires_at);
        match &approval.status {
            ApprovalStatus::Approved { .. } => {
                if expired {
                    return Ok(Some("approval_expired"));
                }
                if let Some(activated_at) = watermark
                    && approval.created_at <= activated_at
                {
                    watermark_blocked = true;
                }
            }
            ApprovalStatus::Pending => {
                if expired {
                    return Ok(Some("approval_expired"));
                }
                return Ok(Some("approval_pending"));
            }
            ApprovalStatus::Denied { .. } => {
                if expired {
                    return Ok(Some("approval_expired"));
                }
                return Ok(Some("approval_denied"));
            }
            ApprovalStatus::Invalidated { .. } => return Ok(Some("approval_invalidated")),
            ApprovalStatus::Expired { .. } => return Ok(Some("approval_expired")),
            ApprovalStatus::Consumed { .. } => return Ok(Some("approval_consumed")),
        }
    }
    if let Some(credential_id) = &refs.credential_id {
        match stores.broker.credential_state(project_id, credential_id) {
            CredentialState::Available => {}
            CredentialState::Locked => return Ok(Some("credential_locked")),
            CredentialState::Unavailable => return Ok(Some("credential_unavailable")),
        }
    }
    if watermark_blocked {
        return Ok(Some("emergency_stop_authority"));
    }
    Ok(None)
}

fn blocked(task: &Task, reason: &str) -> BlockedTask {
    BlockedTask {
        task_id: task.task_id.clone(),
        status: task.status,
        reason: reason.to_string(),
    }
}

/// Receiver used by the single-task waiting wake-up: it can never dispatch
/// and reports every read-back as unavailable, so an unconfirmed dispatched
/// read is marked uncertain instead of retried from this path.
struct NoReadBackReceiver;

impl EffectReceiver for NoReadBackReceiver {
    fn dispatch(
        &mut self,
        _idem_key: &str,
        _effect_id: &str,
        _payload_json: &str,
    ) -> Result<Value, ReceiverError> {
        Err(ReceiverError::Rejected("no_dispatch".to_string()))
    }

    fn read_back(&self, _idem_key: &str) -> ReadBack {
        ReadBack::Unavailable
    }
}

fn checkpoint_state(draft: &CheckpointDraft) -> Result<Value, OrchestratorError> {
    let mut value = serde_json::to_value(draft)?;
    if let Value::Object(map) = &mut value {
        map.insert(
            "schema_version".to_string(),
            json!(CHECKPOINT_SCHEMA_VERSION),
        );
    }
    Ok(value)
}

fn validate_checkpoint(draft: &CheckpointDraft) -> Result<(), OrchestratorError> {
    if draft.step < 0 {
        return Err(OrchestratorError::InvalidCheckpoint("step"));
    }
    validate_text("goal", &draft.goal, MAX_TEXT_CHARS)?;
    validate_text("next_step", &draft.next_step, MAX_TEXT_CHARS)?;
    validate_text_list("progress", &draft.progress)?;
    validate_text_list("remaining_work", &draft.remaining_work)?;
    validate_text_list("decisions", &draft.decisions)?;
    validate_text_list("verification", &draft.verification)?;
    validate_token_list("dependencies", &draft.dependencies)?;
    validate_token_list("pending_approvals", &draft.pending_approvals)?;
    validate_token_list("external_effects", &draft.external_effects)?;
    if draft.artifacts.len() > MAX_LIST_ITEMS {
        return Err(OrchestratorError::InvalidCheckpoint("artifacts"));
    }
    for artifact in &draft.artifacts {
        validate_reference(&artifact.reference)?;
        validate_token(&artifact.integrity)?;
    }
    if let Some(estimate) = &draft.agent_estimate {
        if estimate.remaining_seconds == 0
            || estimate.remaining_seconds > MAX_AGENT_ESTIMATE_SECONDS
        {
            return Err(OrchestratorError::InvalidCheckpoint("agent_estimate"));
        }
        if !validate_eta_model(&estimate.model) {
            return Err(OrchestratorError::InvalidCheckpoint("agent_model"));
        }
    }
    Ok(())
}

fn validate_text(field: &'static str, value: &str, max: usize) -> Result<(), OrchestratorError> {
    if value.is_empty() || value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(OrchestratorError::InvalidCheckpoint(field));
    }
    Ok(())
}

fn validate_text_list(field: &'static str, items: &[String]) -> Result<(), OrchestratorError> {
    if items.len() > MAX_LIST_ITEMS {
        return Err(OrchestratorError::InvalidCheckpoint(field));
    }
    for item in items {
        validate_text(field, item, MAX_ITEM_CHARS)?;
    }
    Ok(())
}

fn validate_token(value: &str) -> Result<(), OrchestratorError> {
    if value.is_empty()
        || value.len() > MAX_TOKEN_CHARS
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
    {
        return Err(OrchestratorError::InvalidCheckpoint("token"));
    }
    Ok(())
}

fn validate_token_list(field: &'static str, items: &[String]) -> Result<(), OrchestratorError> {
    if items.len() > MAX_LIST_ITEMS {
        return Err(OrchestratorError::InvalidCheckpoint(field));
    }
    for item in items {
        validate_token(item).map_err(|_| OrchestratorError::InvalidCheckpoint(field))?;
    }
    Ok(())
}

fn validate_reference(value: &str) -> Result<(), OrchestratorError> {
    if value.is_empty() || value.len() > MAX_ITEM_CHARS {
        return Err(OrchestratorError::InvalidCheckpoint("artifact_reference"));
    }
    if value.starts_with('/') || value.chars().any(char::is_control) {
        return Err(OrchestratorError::InvalidCheckpoint("artifact_reference"));
    }
    for segment in value.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(OrchestratorError::InvalidCheckpoint("artifact_reference"));
        }
        if !segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
        {
            return Err(OrchestratorError::InvalidCheckpoint("artifact_reference"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use impkeeper_core::clock::FixedClock;
    use impkeeper_core::redaction::Redactor;
    use impkeeper_storage::{EffectReceiver, ReadBack};

    struct NoopReceiver;

    impl EffectReceiver for NoopReceiver {
        fn dispatch(
            &mut self,
            _idem_key: &str,
            _effect_id: &str,
            _payload_json: &str,
        ) -> Result<Value, impkeeper_storage::ReceiverError> {
            Ok(Value::Null)
        }

        fn read_back(&self, _idem_key: &str) -> ReadBack {
            ReadBack::NotApplied
        }
    }

    #[test]
    fn recovery_rejects_schema_version_mismatch_before_touching_tasks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("legacy.sqlite");
        let conn = rusqlite::Connection::open(&path).expect("raw sqlite");
        conn.execute_batch(
            "CREATE TABLE schema_migrations (
                version INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                applied_at INTEGER NOT NULL
            );",
        )
        .expect("schema table");
        conn.execute_batch(include_str!("../../../migrations/0001_foundation.sql"))
            .expect("v1");
        conn.execute_batch(include_str!("../../../migrations/0002_security.sql"))
            .expect("v2");
        conn.execute_batch(include_str!(
            "../../../migrations/0003_provider_catalog.sql"
        ))
        .expect("v3");
        conn.execute_batch(
            "INSERT INTO schema_migrations (version, name, applied_at)
             VALUES (1, '0001_foundation', 0), (2, '0002_security', 0),
                    (3, '0003_provider_catalog', 0);",
        )
        .expect("versions");
        drop(conn);
        let clock = FixedClock::new(1_767_225_600);
        let db = Database::open(&path).expect("open legacy");
        let mut orchestrator = Orchestrator::from_database(db);
        let error = orchestrator
            .recover(
                "project-a",
                &mut NoopReceiver,
                &HashMap::new(),
                None,
                &clock,
                &Redactor::empty(),
            )
            .expect_err("schema mismatch must fail");
        assert_eq!(error.label(), "schema_mismatch");
    }

    fn draft() -> CheckpointDraft {
        let mut draft = CheckpointDraft::minimal(1, "recover fixture task", "run verification");
        draft.progress.push("report read".to_string());
        draft.artifacts.push(CheckpointArtifact {
            reference: "artifacts/report.json".to_string(),
            integrity: "sha256:fixture".to_string(),
        });
        draft.pending_approvals.push("approval-1".to_string());
        draft.external_effects.push("idem-1".to_string());
        draft
    }

    #[test]
    fn valid_checkpoint_serializes_with_schema_version() {
        let draft = draft();
        validate_checkpoint(&draft).expect("valid");
        let state = checkpoint_state(&draft).expect("state");
        assert_eq!(state["schema_version"], CHECKPOINT_SCHEMA_VERSION);
        assert_eq!(state["goal"], "recover fixture task");
        assert!(state.get("credentials").is_none());
    }

    #[test]
    fn checkpoint_rejects_unknown_fields_and_unbounded_values() {
        let mut value = serde_json::to_value(draft()).expect("json");
        value["credentials"] = json!("CANARY_SECRET_123");
        let rejected: Result<CheckpointDraft, _> = serde_json::from_value(value);
        assert!(rejected.is_err());

        let mut too_long = draft();
        too_long.progress = vec!["x".repeat(MAX_ITEM_CHARS + 1)];
        assert!(matches!(
            validate_checkpoint(&too_long),
            Err(OrchestratorError::InvalidCheckpoint("progress"))
        ));

        let mut escape = draft();
        escape.artifacts[0].reference = "../outside.txt".to_string();
        assert!(matches!(
            validate_checkpoint(&escape),
            Err(OrchestratorError::InvalidCheckpoint("artifact_reference"))
        ));

        let mut empty_goal = draft();
        empty_goal.goal.clear();
        assert!(matches!(
            validate_checkpoint(&empty_goal),
            Err(OrchestratorError::InvalidCheckpoint("goal"))
        ));
    }

    #[test]
    fn revalidation_reasons_follow_fixed_order() {
        let now = 1_000;
        let mut check = TaskRevalidation::all_clear();
        assert_eq!(check.block_reason(now), None);

        let mut deadline = TaskRevalidation::all_clear();
        deadline.deadline_unix = Some(now);
        deadline.provider_available = false;
        assert_eq!(deadline.block_reason(now), Some("deadline_expired"));

        let mut budget = TaskRevalidation::all_clear();
        budget.budget_remaining = Some(0);
        budget.dependencies_met = false;
        assert_eq!(budget.block_reason(now), Some("budget_exhausted"));

        let mut provider = TaskRevalidation::all_clear();
        provider.provider_available = false;
        provider.dependencies_met = false;
        assert_eq!(provider.block_reason(now), Some("provider_unavailable"));

        let mut dependencies = TaskRevalidation::all_clear();
        dependencies.dependencies_met = false;
        assert_eq!(dependencies.block_reason(now), Some("dependency_unmet"));

        check.provider_available = true;
        assert_eq!(check.block_reason(now), None);
    }
}
