//! WP07 slice 1 orchestrator wrappers over the context engine: retained
//! redacted artifacts, retrieval by range/diagnostics/field/comparison,
//! semantic-compression request counting and rotation records. Every call is
//! explicit trusted-host work; no provider, model, worker or network call is
//! made and no authority or spending is granted.

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_storage::{
    ActionOutput, ActionOutputDraft, ArtifactComparison, ArtifactDiagnostics, ArtifactField,
    ArtifactRange, CacheObservation, CacheObservationDraft, CompressionRequestDraft,
    CompressionResult, CompressionSaturation, CompressionSignal, CompressionSignalDraft,
    ContextArtifact, ContextArtifactDraft, ContextContinuation, ContextHandoverDraft,
    ContextHandoverOutcome, ContextInspector, ContextInspectorDraft, ContextProfileDraft,
    ContextProfileRecord, ContextRotation, ResolvedContextProfile, RetrievedArtifact,
    RotationDraft,
};

pub use impkeeper_storage::context_stable_prefix_sha256;

use crate::{Orchestrator, OrchestratorError};

impl Orchestrator {
    pub fn retain_context_artifact(
        &mut self,
        draft: ContextArtifactDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ContextArtifact, OrchestratorError> {
        Ok(self.db.retain_context_artifact(draft, clock, redactor)?)
    }

    pub fn context_artifact_metadata(
        &self,
        project_id: &str,
        artifact_id: &str,
    ) -> Result<ContextArtifact, OrchestratorError> {
        Ok(self.db.context_artifact_metadata(project_id, artifact_id)?)
    }

    pub fn list_context_artifacts(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ContextArtifact>, OrchestratorError> {
        Ok(self.db.list_context_artifacts(project_id, limit)?)
    }

    pub fn retrieve_context_artifact(
        &self,
        project_id: &str,
        artifact_id: &str,
        clock: &dyn Clock,
    ) -> Result<RetrievedArtifact, OrchestratorError> {
        Ok(self
            .db
            .retrieve_context_artifact(project_id, artifact_id, clock)?)
    }

    pub fn retrieve_context_artifact_range(
        &self,
        project_id: &str,
        artifact_id: &str,
        start: usize,
        end: usize,
        clock: &dyn Clock,
    ) -> Result<ArtifactRange, OrchestratorError> {
        Ok(self
            .db
            .retrieve_context_artifact_range(project_id, artifact_id, start, end, clock)?)
    }

    pub fn context_artifact_diagnostics(
        &self,
        project_id: &str,
        artifact_id: &str,
        clock: &dyn Clock,
    ) -> Result<ArtifactDiagnostics, OrchestratorError> {
        Ok(self
            .db
            .context_artifact_diagnostics(project_id, artifact_id, clock)?)
    }

    pub fn context_artifact_field(
        &self,
        project_id: &str,
        artifact_id: &str,
        field: &str,
        clock: &dyn Clock,
    ) -> Result<ArtifactField, OrchestratorError> {
        Ok(self
            .db
            .context_artifact_field(project_id, artifact_id, field, clock)?)
    }

    pub fn compare_context_artifacts(
        &self,
        project_id: &str,
        left_artifact_id: &str,
        right_artifact_id: &str,
        clock: &dyn Clock,
    ) -> Result<ArtifactComparison, OrchestratorError> {
        Ok(self.db.compare_context_artifacts(
            project_id,
            left_artifact_id,
            right_artifact_id,
            clock,
        )?)
    }

    pub fn prune_expired_context_artifacts(
        &mut self,
        project_id: &str,
        clock: &dyn Clock,
    ) -> Result<u64, OrchestratorError> {
        Ok(self.db.prune_expired_context_artifacts(project_id, clock)?)
    }

    pub fn request_semantic_compression(
        &mut self,
        draft: CompressionRequestDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CompressionResult, OrchestratorError> {
        Ok(self
            .db
            .request_semantic_compression(draft, clock, redactor)?)
    }

    pub fn report_compression_incompatibility(
        &mut self,
        draft: CompressionSignalDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CompressionSignal, OrchestratorError> {
        Ok(self
            .db
            .report_compression_incompatibility(draft, clock, redactor)?)
    }

    pub fn clear_compression_signal(
        &mut self,
        project_id: &str,
        model: &str,
        action: &str,
        actor: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CompressionSignal, OrchestratorError> {
        Ok(self
            .db
            .clear_compression_signal(project_id, model, action, actor, clock, redactor)?)
    }

    pub fn clear_compression_saturation(
        &mut self,
        project_id: &str,
        task_id: Option<&str>,
        actor: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CompressionSaturation, OrchestratorError> {
        Ok(self
            .db
            .clear_compression_saturation(project_id, task_id, actor, clock, redactor)?)
    }

    pub fn compress_action_output(
        &self,
        draft: ActionOutputDraft<'_>,
    ) -> Result<ActionOutput, OrchestratorError> {
        Ok(self.db.compress_action_output(draft)?)
    }

    pub fn compression_request_state(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<u32, OrchestratorError> {
        Ok(self.db.compression_request_state(project_id, task_id)?)
    }

    pub fn rotate_context(
        &mut self,
        draft: RotationDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ContextRotation, OrchestratorError> {
        Ok(self.db.rotate_context(draft, clock, redactor)?)
    }

    pub fn list_context_rotations(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<ContextRotation>, OrchestratorError> {
        Ok(self.db.list_context_rotations(project_id, task_id)?)
    }

    pub fn context_handover_task(
        &mut self,
        draft: ContextHandoverDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ContextHandoverOutcome, OrchestratorError> {
        Ok(self.db.context_handover_task(draft, clock, redactor)?)
    }

    pub fn context_continuation(
        &self,
        project_id: &str,
        task_id: &str,
        target_provider: &str,
        target_model: &str,
        target_context_tokens: Option<u64>,
    ) -> Result<ContextContinuation, OrchestratorError> {
        Ok(self.db.context_continuation(
            project_id,
            task_id,
            target_provider,
            target_model,
            target_context_tokens,
        )?)
    }

    pub fn set_context_profile(
        &mut self,
        draft: ContextProfileDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ContextProfileRecord, OrchestratorError> {
        Ok(self.db.set_context_profile(draft, clock, redactor)?)
    }

    pub fn resolve_context_profile(
        &self,
        project_id: &str,
        task_id: &str,
        agent_id: Option<&str>,
    ) -> Result<ResolvedContextProfile, OrchestratorError> {
        Ok(self
            .db
            .resolve_context_profile(project_id, task_id, agent_id)?)
    }

    pub fn record_cache_observation(
        &mut self,
        draft: CacheObservationDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<CacheObservation, OrchestratorError> {
        Ok(self.db.record_cache_observation(draft, clock, redactor)?)
    }

    pub fn list_cache_observations(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<CacheObservation>, OrchestratorError> {
        Ok(self.db.list_cache_observations(project_id, task_id)?)
    }

    pub fn context_inspector(
        &self,
        draft: ContextInspectorDraft<'_>,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ContextInspector, OrchestratorError> {
        Ok(self.db.context_inspector(draft, redactor)?)
    }
}
