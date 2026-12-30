//! WP08 slices 4–5 orchestrator wrappers over project knowledge records, memory
//! lifecycle, preference capture, global promotion, reviews, the scope-keyed
//! project index, retention purge, project deletion, boundary settings,
//! redacted export, the aggregate-only cross-project boundary, index/retrieval
//! telemetry observations and the semantic-backend status probe. Every call
//! is explicit trusted-host work; no provider, model, embedding, vector or
//! network call is made, and no task, authority or spending state is changed.

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_extensions::ScopeContext;
use impkeeper_knowledge::{
    IndexTelemetryDraft, IndexTelemetryRecord, KnowledgeFlagRecord, KnowledgeRecord,
    KnowledgeTelemetrySummary, ProjectSnapshot, RetrievalTelemetryDraft, RetrievalTelemetryRecord,
    SearchRequest, SearchResponse, SemanticBackendStatus, SemanticScorer,
};
use impkeeper_storage::{
    AggregateExportOutcome, AggregateExportRequest, BoundarySettingsDraft, BoundarySettingsRecord,
    ExperienceDecayOutcome, ExperienceVerification, ExtensionKey, FreshnessOutcome,
    GlobalPromotionResolution, IndexScopeState, IndexSnapshotOutcome, KnowledgeDeletion,
    KnowledgeRecordDraft, KnowledgeReviewResolution, PreferenceCapture, PreferenceCaptureOutcome,
    PreferenceRow, ProjectDeletionOutcome, ProjectExportOutcome, PromotionOutcome,
    PromotionRequestRow, PruneOutcome, QuarantinedRecord, RebuildOutcome, RetentionPolicyDraft,
    RetentionPolicyRecord, RetentionPurgeOutcome, ReviewOutcome, ReviewRequestRow,
    ScopedExtensionRetrieval, TelemetryPruneDraft, TelemetryPruneOutcome,
};

use crate::{Orchestrator, OrchestratorError};

impl Orchestrator {
    pub fn save_knowledge_record(
        &mut self,
        draft: &KnowledgeRecordDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<KnowledgeRecord, OrchestratorError> {
        Ok(self.db.save_knowledge_record(draft, clock, redactor)?)
    }

    pub fn get_knowledge_record(
        &self,
        project_id: &str,
        knowledge_id: &str,
    ) -> Result<KnowledgeRecord, OrchestratorError> {
        Ok(self.db.get_knowledge_record(project_id, knowledge_id)?)
    }

    pub fn list_knowledge_records(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<KnowledgeRecord>, OrchestratorError> {
        Ok(self.db.list_knowledge_records(project_id, limit)?)
    }

    pub fn delete_knowledge_record(
        &mut self,
        project_id: &str,
        knowledge_id: &str,
        actor: &str,
        authorized: bool,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<KnowledgeDeletion, OrchestratorError> {
        Ok(self.db.delete_knowledge_record(
            project_id,
            knowledge_id,
            actor,
            authorized,
            clock,
            redactor,
        )?)
    }

    pub fn resolve_experience_verification(
        &mut self,
        verification: &ExperienceVerification<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<KnowledgeRecord, OrchestratorError> {
        Ok(self
            .db
            .resolve_experience_verification(verification, clock, redactor)?)
    }

    pub fn apply_experience_decay(
        &mut self,
        project_id: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExperienceDecayOutcome, OrchestratorError> {
        Ok(self
            .db
            .apply_experience_decay(project_id, clock, redactor)?)
    }

    pub fn index_project_snapshot(
        &mut self,
        snapshot: &ProjectSnapshot,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<IndexSnapshotOutcome, OrchestratorError> {
        Ok(self.db.index_project_snapshot(snapshot, clock, redactor)?)
    }

    pub fn rebuild_project_index(
        &mut self,
        snapshot: &ProjectSnapshot,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<RebuildOutcome, OrchestratorError> {
        Ok(self.db.rebuild_project_index(snapshot, clock, redactor)?)
    }

    pub fn index_freshness(
        &self,
        snapshot: &ProjectSnapshot,
    ) -> Result<FreshnessOutcome, OrchestratorError> {
        Ok(self.db.index_freshness(snapshot)?)
    }

    pub fn list_index_scopes(
        &self,
        project_id: &str,
    ) -> Result<Vec<IndexScopeState>, OrchestratorError> {
        Ok(self.db.list_index_scopes(project_id)?)
    }

    pub fn prune_index_scope(
        &mut self,
        project_id: &str,
        branch: &str,
        worktree: &str,
    ) -> Result<PruneOutcome, OrchestratorError> {
        Ok(self.db.prune_index_scope(project_id, branch, worktree)?)
    }

    pub fn search_project_knowledge(
        &self,
        request: &SearchRequest,
        changed_paths: &[String],
    ) -> Result<SearchResponse, OrchestratorError> {
        Ok(self.db.search_project_knowledge(request, changed_paths)?)
    }

    pub fn search_project_knowledge_with_scorer(
        &self,
        request: &SearchRequest,
        changed_paths: &[String],
        semantic_scorer: Option<&dyn SemanticScorer>,
    ) -> Result<SearchResponse, OrchestratorError> {
        Ok(self
            .db
            .search_project_knowledge_with_scorer(request, changed_paths, semantic_scorer)?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn search_project_knowledge_with_activated_extension(
        &mut self,
        request: &SearchRequest,
        changed_paths: &[String],
        context: &ScopeContext,
        key: &ExtensionKey<'_>,
        actor: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ScopedExtensionRetrieval, OrchestratorError> {
        Ok(self.db.search_project_knowledge_with_activated_extension(
            request,
            changed_paths,
            context,
            key,
            actor,
            clock,
            redactor,
        )?)
    }

    pub fn knowledge_flags(
        &self,
        project_id: &str,
    ) -> Result<Vec<KnowledgeFlagRecord>, OrchestratorError> {
        Ok(self.db.knowledge_flags(project_id)?)
    }

    pub fn capture_preference(
        &mut self,
        capture: &PreferenceCapture<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<PreferenceCaptureOutcome, OrchestratorError> {
        Ok(self.db.capture_preference(capture, clock, redactor)?)
    }

    pub fn list_knowledge_preferences(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<PreferenceRow>, OrchestratorError> {
        Ok(self.db.list_knowledge_preferences(project_id, limit)?)
    }

    pub fn list_knowledge_promotion_requests(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<PromotionRequestRow>, OrchestratorError> {
        Ok(self
            .db
            .list_knowledge_promotion_requests(project_id, limit)?)
    }

    pub fn resolve_global_promotion(
        &mut self,
        resolution: &GlobalPromotionResolution<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<PromotionOutcome, OrchestratorError> {
        Ok(self
            .db
            .resolve_global_promotion(resolution, clock, redactor)?)
    }

    pub fn request_knowledge_review(
        &mut self,
        project_id: &str,
        knowledge_id: &str,
        clock: &dyn Clock,
    ) -> Result<ReviewRequestRow, OrchestratorError> {
        Ok(self
            .db
            .request_knowledge_review(project_id, knowledge_id, clock)?)
    }

    pub fn list_knowledge_reviews(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ReviewRequestRow>, OrchestratorError> {
        Ok(self.db.list_knowledge_reviews(project_id, limit)?)
    }

    pub fn list_quarantined_knowledge(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<QuarantinedRecord>, OrchestratorError> {
        Ok(self.db.list_quarantined_knowledge(project_id, limit)?)
    }

    pub fn resolve_knowledge_review(
        &mut self,
        resolution: &KnowledgeReviewResolution<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ReviewOutcome, OrchestratorError> {
        Ok(self
            .db
            .resolve_knowledge_review(resolution, clock, redactor)?)
    }

    pub fn set_knowledge_retention_policy(
        &mut self,
        draft: &RetentionPolicyDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<RetentionPolicyRecord, OrchestratorError> {
        Ok(self
            .db
            .set_knowledge_retention_policy(draft, clock, redactor)?)
    }

    pub fn knowledge_retention_policy(
        &self,
        project_id: &str,
    ) -> Result<Option<RetentionPolicyRecord>, OrchestratorError> {
        Ok(self.db.knowledge_retention_policy(project_id)?)
    }

    pub fn apply_knowledge_retention(
        &mut self,
        project_id: &str,
        actor: &str,
        authorized: bool,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<RetentionPurgeOutcome, OrchestratorError> {
        Ok(self
            .db
            .apply_knowledge_retention(project_id, actor, authorized, clock, redactor)?)
    }

    pub fn delete_project_knowledge(
        &mut self,
        project_id: &str,
        actor: &str,
        authorized: bool,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ProjectDeletionOutcome, OrchestratorError> {
        Ok(self
            .db
            .delete_project_knowledge(project_id, actor, authorized, clock, redactor)?)
    }

    pub fn configure_knowledge_boundary(
        &mut self,
        draft: &BoundarySettingsDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<BoundarySettingsRecord, OrchestratorError> {
        Ok(self
            .db
            .configure_knowledge_boundary(draft, clock, redactor)?)
    }

    pub fn knowledge_boundary_settings(
        &self,
        project_id: &str,
    ) -> Result<BoundarySettingsRecord, OrchestratorError> {
        Ok(self.db.knowledge_boundary_settings(project_id)?)
    }

    pub fn export_project_knowledge(
        &mut self,
        project_id: &str,
        export_id: &str,
        actor: &str,
        authorized_sensitive: bool,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ProjectExportOutcome, OrchestratorError> {
        Ok(self.db.export_project_knowledge(
            project_id,
            export_id,
            actor,
            authorized_sensitive,
            clock,
            redactor,
        )?)
    }

    pub fn export_knowledge_aggregate(
        &mut self,
        request: &AggregateExportRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<AggregateExportOutcome, OrchestratorError> {
        Ok(self
            .db
            .export_knowledge_aggregate(request, clock, redactor)?)
    }

    pub fn record_index_telemetry(
        &mut self,
        draft: &IndexTelemetryDraft,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<IndexTelemetryRecord, OrchestratorError> {
        Ok(self.db.record_index_telemetry(draft, clock, redactor)?)
    }

    pub fn record_retrieval_telemetry(
        &mut self,
        draft: &RetrievalTelemetryDraft,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<RetrievalTelemetryRecord, OrchestratorError> {
        Ok(self.db.record_retrieval_telemetry(draft, clock, redactor)?)
    }

    pub fn list_knowledge_index_telemetry(
        &self,
        project_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<IndexTelemetryRecord>, OrchestratorError> {
        Ok(self
            .db
            .list_knowledge_index_telemetry(project_id, after_seq, limit)?)
    }

    pub fn list_knowledge_retrieval_telemetry(
        &self,
        project_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<RetrievalTelemetryRecord>, OrchestratorError> {
        Ok(self
            .db
            .list_knowledge_retrieval_telemetry(project_id, after_seq, limit)?)
    }

    pub fn knowledge_telemetry_summary(
        &self,
        project_id: &str,
    ) -> Result<KnowledgeTelemetrySummary, OrchestratorError> {
        Ok(self.db.knowledge_telemetry_summary(project_id)?)
    }

    pub fn prune_knowledge_telemetry(
        &mut self,
        draft: &TelemetryPruneDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<TelemetryPruneOutcome, OrchestratorError> {
        Ok(self.db.prune_knowledge_telemetry(draft, clock, redactor)?)
    }

    pub fn semantic_backend_status(&self) -> Result<SemanticBackendStatus, OrchestratorError> {
        Ok(self.db.semantic_backend_status()?)
    }
}
