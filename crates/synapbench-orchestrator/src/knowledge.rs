//! WP08 slice 3 orchestrator wrappers over project knowledge records, memory
//! lifecycle, preference capture, global promotion, reviews and the
//! scope-keyed project index. Every call is explicit trusted-host work; no
//! provider, model, embedding, vector or network call is made, and no task,
//! authority or spending state is changed.

use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_knowledge::{
    KnowledgeFlagRecord, KnowledgeRecord, ProjectSnapshot, SearchRequest, SearchResponse,
    SemanticScorer,
};
use synapbench_storage::{
    FreshnessOutcome, GlobalPromotionResolution, IndexScopeState, IndexSnapshotOutcome,
    KnowledgeDeletion, KnowledgeRecordDraft, KnowledgeReviewResolution, PreferenceCapture,
    PreferenceCaptureOutcome, PreferenceRow, PromotionOutcome, PromotionRequestRow, PruneOutcome,
    QuarantinedRecord, RebuildOutcome, ReviewOutcome, ReviewRequestRow,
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
}
