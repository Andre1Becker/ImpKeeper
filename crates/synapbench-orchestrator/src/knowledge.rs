//! WP08 slice 1 orchestrator wrappers over project knowledge records and the
//! project-scoped derived index. Every call is explicit trusted-host work; no
//! provider, model, embedding, vector or network call is made, and no task,
//! authority or spending state is changed.

use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_knowledge::{
    KnowledgeFlagRecord, KnowledgeRecord, ProjectSnapshot, SearchRequest, SearchResponse,
};
use synapbench_storage::{
    IndexSnapshotOutcome, KnowledgeDeletion, KnowledgeRecordDraft, RebuildOutcome,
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

    pub fn search_project_knowledge(
        &self,
        request: &SearchRequest,
        changed_paths: &[String],
    ) -> Result<SearchResponse, OrchestratorError> {
        Ok(self.db.search_project_knowledge(request, changed_paths)?)
    }

    pub fn knowledge_flags(
        &self,
        project_id: &str,
    ) -> Result<Vec<KnowledgeFlagRecord>, OrchestratorError> {
        Ok(self.db.knowledge_flags(project_id)?)
    }
}
