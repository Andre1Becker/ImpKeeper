//! SQLite storage, migrations, atomic state/event persistence, replay cursors,
//! journal-based recovery and the WP05 orchestrator persistence boundary.

pub mod activity_achievements;
pub mod approvals;
pub mod arbitration;
pub mod autonomy;
pub mod compression_signals;
pub mod conflicts;
pub mod context_engine;
pub mod context_handover;
pub mod context_inspector;
pub mod context_profiles;
pub mod conversations;
pub mod db;
pub mod delegation;
pub mod drift;
pub mod emergency_stop;
pub mod error;
pub mod eta;
mod eta_history;
mod evidence;
pub mod extensions;
pub mod extensions_hooks;
pub mod extensions_provenance;
pub mod extensions_workflows;
pub mod failover;
pub mod file_changes;
pub mod fork;
pub mod handover;
pub mod health;
pub mod impact;
pub mod knowledge;
pub mod knowledge_boundary;
pub mod knowledge_telemetry;
pub mod loop_detection;
pub mod migrations;
pub mod orchestrator;
pub mod performance_registry;
pub mod quota;
pub mod receiver;
pub mod registry;
pub mod replay_view;
pub mod resources;
pub mod route_policy;
pub mod setup;
pub mod task_telemetry;
pub mod telemetry;
pub mod triggers;

pub use activity_achievements::{
    ACTIVITY_ACHIEVEMENTS_SCHEMA_REASON, has_activity_achievements_schema,
};
pub use approvals::{
    APPROVALS_CONFLICT_LABEL, APPROVALS_INVALID_LABEL, APPROVALS_REDACTION_LABEL,
    APPROVALS_SCHEMA_REASON, ApprovalRecord, ApprovalRecordStatus, DurableApprovalStore,
    MAX_APPROVAL_ACTOR_CHARS, MAX_APPROVAL_ID_CHARS, MAX_APPROVAL_PARAMETERS_BYTES,
    MAX_APPROVAL_REASON_CHARS, MAX_APPROVAL_TARGET_CHARS, MAX_APPROVAL_TOKEN_CHARS,
    has_approvals_schema,
};
pub use arbitration::{
    ResultCandidate, ResultCandidateInput, ResultConflict, ResultEvidenceClass, ResultSelection,
    ResultSelectionRequest,
};
pub use compression_signals::{
    ActionOutput, ActionOutputDraft, COMPRESSION_SIGNAL_SCHEMA_REASON, CompressionSaturation,
    CompressionSignal, CompressionSignalDraft, MAX_ACTIVE_COMPRESSION_SIGNALS,
    MAX_COMPRESSION_SIGNALS_PER_TASK, SaturationScope,
};
pub use conflicts::{
    ConflictPromotionDraft, DiscardConflictRequest, MAX_CONFLICT_CANDIDATES, WriteCandidate,
    WriteCandidateInput, WriteConflict, WriteConflictState, conflict_promotion_effect_id,
    conflict_promotion_idem_key,
};
pub use context_engine::{
    ArtifactAvailability, ArtifactComparison, ArtifactDiagnostics, ArtifactField, ArtifactRange,
    CONTEXT_ENGINE_SCHEMA_REASON, CompressionRequestDraft, CompressionResult, ContextArtifact,
    ContextArtifactDraft, ContextRotation, MAX_CONTEXT_ARTIFACT_BYTES,
    MAX_CONTEXT_ARTIFACT_FIELD_CHARS, MAX_CONTEXT_ARTIFACT_ID_CHARS, MAX_CONTEXT_ARTIFACT_LIST,
    MAX_CONTEXT_ARTIFACT_RETENTION_SECONDS, MAX_CONTEXT_ROTATION_ACTOR_CHARS,
    MAX_CONTEXT_ROTATION_NOTE_CHARS, MAX_CONTEXT_ROTATIONS, RetrievedArtifact, RotationDraft,
    parse_rotation_reason,
};
pub use context_handover::{
    ContextContinuation, ContextHandoverDraft, ContextHandoverOutcome, HOST_AUTHORITY_KINDS,
    SEMANTIC_KIND_PREFIX, rotation_reason_allowed,
};
pub use context_inspector::{
    CONTEXT_CACHE_SCHEMA_REASON, CONTEXT_CACHE_TABLES, CacheObservation, CacheObservationDraft,
    ContextInspector, ContextInspectorDraft, InspectorCacheSummary, InspectorCompositionEntry,
    InspectorRotationReason, InspectorSavings, InspectorSection, InspectorSectionDraft,
    InspectorUsage, MAX_CACHE_OBSERVATIONS, context_stable_prefix_sha256,
};
pub use context_profiles::{
    CONTEXT_PROFILE_SCHEMA_REASON, CONTEXT_PROFILE_TABLES, ContextProfileDraft,
    ContextProfileRecord, ResolvedContextProfile,
};
pub use db::{
    Checkpoint, Database, JournalEntry, JournalState, NewEffect, RecoveryOutcome, ReplayOutcome,
    Task, Transition,
};
pub use delegation::{
    DelegationFence, DelegationJoin, DelegationRecord, DelegationSlot, DelegationState,
};
pub use drift::{
    DEFAULT_STAGNATION_WINDOW, DRIFT_SCHEMA_REASON, DRIFT_STOP_REASON, DRIFT_TABLES, DriftFinding,
    DriftKind, GoalContract, GoalContractDraft, MAX_DRIFT_FINDINGS, MAX_DRIFT_LIST,
    MAX_DRIFT_TOKEN_CHARS, MAX_GOAL_CRITERIA, MAX_GOAL_NON_GOALS, MAX_GOAL_SCOPE,
    MAX_PROGRESS_LIST, MAX_PROGRESS_REPORTS_PER_ATTEMPT, MAX_SCOPE_PATH_BYTES,
    MAX_STAGNATION_WINDOW, MIN_STAGNATION_WINDOW, ProgressOutcome, ProgressReport,
    ProgressReportInput, ProgressReportResult, STAGNATION_ESCALATED_REASON,
    STAGNATION_ESCALATION_STOPS, STAGNATION_STOP_REASON, StagnationStop,
};
pub use emergency_stop::{
    EMERGENCY_ACTIVE_LABEL, EMERGENCY_NOT_RELEASED_LABEL, EMERGENCY_SCHEMA_REASON,
    EmergencyInterruptedTask, EmergencyStopHistoryEntry, EmergencyStopReport, EmergencyStopState,
    EmergencyTaskRef, EmergencyTriggerRef, EmergencyUncertainEffect, MAX_EMERGENCY_ACTOR_CHARS,
    MAX_EMERGENCY_HISTORY, MAX_EMERGENCY_REPORT_ROWS, MAX_EMERGENCY_SELECTION,
};
pub use error::StorageError;
pub use eta::{
    ETA_ROUNDING_SECONDS, ETA_SCHEMA_REASON, EtaAgentHint, EtaBoundDraft, EtaScope, EtaSource,
    EtaStage, EtaValue, MAX_AGENT_ESTIMATE_SECONDS, MAX_ETA_BOUND_SECONDS, MAX_ETA_HISTORY,
    MAX_ETA_MODEL_CHARS, MAX_ETA_SLOT_CHARS, eta_value_valid, round_eta_to_5_min,
    validate_eta_model,
};
pub use eta_history::MIN_ETA_HISTORY_SAMPLES;
pub use evidence::{
    CheckpointDelegationLink, CheckpointEvidenceRequest, DelegationReceipt, LinkedCheckpoint,
    MAX_CHECKPOINT_DELEGATION_LINKS,
};
pub use extensions::{
    EXTENSION_SCHEMA_REASON, EXTENSION_TABLES, ExtensionActivationRecord,
    ExtensionActivationRequest, ExtensionAuditRecord, ExtensionBlockOutcome, ExtensionBlockRecord,
    ExtensionBlockRequest, ExtensionCacheEntryRecord, ExtensionCacheOutcome,
    ExtensionDeletionOutcome, ExtensionInstallOutcome, ExtensionInstallRecord,
    ExtensionInstallRequest, ExtensionInstructions, ExtensionKey, ExtensionLockEntryOutcome,
    ExtensionLockRevisionRecord, ExtensionLockWriteOutcome, ExtensionLockfileRequest,
    ExtensionMcpAccessRequest, ExtensionMcpCallCompletion, ExtensionMcpCallRecord,
    ExtensionMcpCallRequest, ExtensionMcpHealthCompletion, ExtensionMcpHealthRecord,
    ExtensionMcpPlan, ExtensionMcpRegisterRequest, ExtensionMcpServerRecord,
    ExtensionOverviewRecord, ExtensionProjectDeletion, ExtensionReproduceOutcome,
    ExtensionReproduceRequest, ExtensionReviewRecord, ExtensionReviewRequest,
    ExtensionRollbackOutcome, ExtensionRollbackRequest, ExtensionScopeChange,
    ExtensionUpdateCheckOutcome, ExtensionUpdateCheckRequest, ExtensionUpdateNotificationRecord,
    ExtensionUpdatePreview, ExtensionUpdatePreviewRequest, ExtensionWorkerCompletion,
    ExtensionWorkerPlan, ExtensionWorkerRequest, ExtensionWorkerRunRecord, InstallTarget,
    MAX_EXTENSION_ACTOR_CHARS, MAX_EXTENSION_APPROVAL_REF_CHARS, MAX_EXTENSION_LIST,
    MAX_EXTENSION_PROJECT_CHARS, MAX_EXTENSION_REASON_CHARS, ScopedExtensionRetrieval,
};
pub use file_changes::{
    FileChange, FileChangeKind, FileChangeScope, FileChangeState, MAX_FILE_CHANGE_BYTES,
    NewFileChange,
};
pub use fork::{ForkRequest, TaskFork};

pub use extensions_provenance::{
    ExtensionAdvisoryOutcome, ExtensionAdvisoryRecord, ExtensionAdvisoryRequest,
    ExtensionAdvisoryScope, ExtensionCompatibilityOutcome, ExtensionCompatibilityRecord,
    ExtensionCompatibilityRequest, ExtensionDevSessionOutcome, ExtensionDevSessionRecord,
    ExtensionDevSessionRequest, ExtensionDevValidationOutcome, ExtensionDevValidationRecord,
    ExtensionDevValidationRequest, ExtensionProvenanceOutcome, ExtensionProvenanceRecord,
    ExtensionProvenanceRequest, ExtensionRegistryFilter, ExtensionRegistryOutcome,
    ExtensionRegistryRecord, ExtensionSdkOutcome, ExtensionSdkRecord,
    ExtensionTelemetryPruneOutcome, ExtensionTelemetryPruneRequest, ExtensionTelemetryRecord,
    ExtensionTrustRecord,
};
pub use failover::{
    FailoverActionDraft, FailoverApplication, FailoverAppliedAction, FailoverApplyDraft,
    FailoverContextBuildDraft, FailoverHandoverDraft,
};
pub use handover::{
    ContextEntry, ContextEntryDraft, ContextSnapshotDraft, HandoverDraft, HandoverKind,
    HandoverOutcome, MAX_CONTEXT_ENTRIES, MAX_CONTEXT_ENTRY_CHARS, MAX_CONTEXT_ENTRY_KIND_CHARS,
    MAX_HANDOVER_ACTOR_CHARS, MAX_HANDOVER_LIST, MAX_HANDOVER_NOTE_CHARS, MAX_HANDOVER_ROUTE_CHARS,
    MAX_HANDOVER_SESSION_CHARS, MAX_LOSS_NOTE_CHARS, MAX_LOSS_NOTES,
    SESSION_HANDOVER_SCHEMA_REASON, TaskContextSnapshot, TaskHandover, protected_context_floor,
};
pub use health::{
    ActiveHealthConfig, ActiveHealthConfigDraft, ActiveHealthProbe, HEALTH_CLOCK_SCHEMA_REASON,
    PersistentFaultRecord, PersistentFaultState, ProbeOutcome,
};
pub use impact::{
    IMPACT_APPROVAL_OPERATION, IMPACT_APPROVAL_RISK, IMPACT_APPROVAL_TOOL,
    IMPACT_BUDGET_SCHEMA_REASON, ImpactAdmissionOutcome, ImpactAdmitRequest, ImpactLedgerRow,
    MAX_IMPACT_LEDGER_LIST, PendingImpactApproval,
};
pub use impkeeper_core::resource::{
    MAX_RESOURCE_LEASE_LIST, MAX_RESOURCE_LEASE_SECONDS, MAX_RESOURCE_NAME_CHARS,
    MAX_RESOURCE_WAIT_SECONDS, MIN_RESOURCE_LEASE_SECONDS, ResourceKind, ResourceLeaseMode,
    ResourceLeaseState, is_valid_resource_name,
};
pub use impkeeper_extensions::WorkerInput;
pub use knowledge::{
    ExperienceDecayOutcome, ExperienceVerification, FreshnessOutcome, GlobalPromotionResolution,
    IndexScopeState, IndexSnapshotOutcome, KNOWLEDGE_SCHEMA_REASON, KNOWLEDGE_TABLES,
    KnowledgeDeletion, KnowledgeRecordDraft, KnowledgeReviewResolution, MAX_INDEX_SCOPES,
    MAX_KNOWLEDGE_LIST, PreferenceCapture, PreferenceCaptureOutcome, PreferenceRow,
    PromotionOutcome, PromotionRequestRow, PruneOutcome, QuarantinedRecord, RebuildOutcome,
    ReviewOutcome, ReviewRequestRow,
};
pub use knowledge_boundary::{
    AggregateExportOutcome, AggregateExportRequest, AggregateLayerCount, BoundarySettingsDraft,
    BoundarySettingsRecord, ExportAuditRow, ProjectDeletionOutcome, ProjectExportOutcome,
    RetentionPolicyDraft, RetentionPolicyRecord, RetentionPurgeOutcome,
};
pub use knowledge_telemetry::{TelemetryPruneDraft, TelemetryPruneOutcome};
pub use loop_detection::{
    LOOP_ESCALATION_STOPS, LOOP_STOP_REASON, LoopEvidence, LoopStop, LoopTrigger,
    MAX_LOOP_EVIDENCE, MAX_STEP_OUTCOMES_PER_ATTEMPT, StepKind, StepOutcome, StepOutcomeInput,
    StepOutcomeResult, StrategyChange, StrategyChangeRequest, loop_threshold,
};
pub use migrations::{AppliedMigration, MIGRATIONS};
pub use orchestrator::{
    AttemptMode, CheckpointVersion, ClaimedTask, FinishOutcome, LeaseProof, SteerUpdate,
    SteeringRecord, TaskAttempt, TaskLease, WaitRequest,
};
pub use quota::{
    BreakerState, CircuitBreakerRecord, DecisionExclusion, DecisionExclusionDraft,
    FailoverDecision, FailoverDecisionDraft, MAX_BREAKER_CONSECUTIVE_FAILURES, MAX_QUOTA_LIST,
    MAX_QUOTA_SCOPE_REF_CHARS, QUOTA_FAILOVER_SCHEMA_REASON, QuotaLineDraft, QuotaReservationLine,
    QuotaReserveDraft, QuotaSnapshot, QuotaSnapshotDraft, QuotaWaitDraft,
};
pub use receiver::{EffectReceiver, ReadBack, ReadBackMode, ReceiverError, SqliteEffectReceiver};
pub use replay_view::{
    MAX_REPLAY_VIEW_ENTRIES, MAX_REPLAY_VIEW_EVENTS, REPLAY_VIEW_VERSION, ReplayView,
};
pub use resources::{
    RESOURCE_ARBITRATION_SCHEMA_REASON, ResourceAcquireOutcome, ResourceAcquireRequest,
    ResourceLease, ResourceReleaseRequest, ResourceRenewRequest,
};
pub use route_policy::{
    EffectiveRoutePolicy, EffectiveRoutePolicyInput, MAX_ROUTE_LIST, MAX_ROUTE_NOTE_CHARS,
    MAX_ROUTE_PIN_TOKEN_CHARS, MAX_ROUTE_PROVIDER_LIST, MAX_ROUTE_PROVIDER_TOKEN_CHARS,
    MAX_ROUTE_SCOPE_REF_CHARS, ROUTE_POLICY_SCHEMA_REASON, RouteExplanation, RouteExplanationDraft,
    RouteExplanationEvaluation, RouteExplanationEvaluationInput, RouteScopeSetting,
    RouteScopeSettingDraft, RouteScopeStackEntry, RouteScopeStackEntryInput, RouteSettingSources,
    route_pin_change_required,
};
pub use telemetry::{
    CostEvidenceDraft, CostEvidenceRecord, CostEvidenceSummary, CurrencyCostTotals, LabelCount,
    PricingSnapshotDraft, TELEMETRY_LABEL_ORDER, TokenLabelTotals,
};
pub use triggers::{
    MAX_TRIGGER_ACTOR_CHARS, MAX_TRIGGER_BUDGET_TOKENS, MAX_TRIGGER_DEADLINE_SECONDS,
    MAX_TRIGGER_HISTORY, MAX_TRIGGER_ID_CHARS, MAX_TRIGGER_INTERVAL_SECONDS, MAX_TRIGGER_SCAN_DAYS,
    MAX_TRIGGER_TEMPLATE_CHARS, MAX_TRIGGER_TIMEZONE_CHARS, MIN_TRIGGER_INTERVAL_SECONDS,
    MissedPolicy, TriggerControl, TriggerDefinition, TriggerDraft, TriggerFiring, TriggerKind,
    TriggerOutcome, TriggerPlan, TriggerPlanOutcome, TriggerState, TriggerUpdateRequest,
    trigger_task_id,
};
