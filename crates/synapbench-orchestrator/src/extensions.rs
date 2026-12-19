//! WP09 slice 1 orchestrator wrappers over the extension registry: package
//! install as `installed_disabled`, permission review, scoped activation of
//! declarative skills, deactivation and revocation, the metadata-only lazy
//! catalog, the instruction loader, the exposure projection, the append-only
//! audit listing and project deletion. Every call is explicit trusted-host
//! work; no task, authority, spending or lease state changes, and no
//! provider, model, worker, MCP or network call is made and no extension code
//! is executed.

use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_extensions::{
    CatalogEntry, CatalogFilter, ExposureProjection, FileEntry, ScopeContext,
};
use synapbench_storage::{
    ExtensionActivationRecord, ExtensionActivationRequest, ExtensionAuditRecord,
    ExtensionDeletionOutcome, ExtensionInstallOutcome, ExtensionInstallRecord,
    ExtensionInstallRequest, ExtensionInstructions, ExtensionKey, ExtensionProjectDeletion,
    ExtensionReviewRecord, ExtensionReviewRequest, ExtensionScopeChange,
};

use crate::{Orchestrator, OrchestratorError};

impl Orchestrator {
    pub fn install_extension_package(
        &mut self,
        request: &ExtensionInstallRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionInstallOutcome, OrchestratorError> {
        Ok(self
            .db
            .install_extension_package(request, clock, redactor)?)
    }

    pub fn get_extension_install(
        &self,
        project_id: &str,
        key: &ExtensionKey<'_>,
    ) -> Result<ExtensionInstallRecord, OrchestratorError> {
        Ok(self.db.get_extension_install(project_id, key)?)
    }

    pub fn list_extension_installs(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionInstallRecord>, OrchestratorError> {
        Ok(self.db.list_extension_installs(project_id, limit)?)
    }

    pub fn list_extension_files(
        &self,
        project_id: &str,
        key: &ExtensionKey<'_>,
    ) -> Result<Vec<FileEntry>, OrchestratorError> {
        Ok(self.db.list_extension_files(project_id, key)?)
    }

    pub fn review_extension_permissions(
        &mut self,
        request: &ExtensionReviewRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionReviewRecord, OrchestratorError> {
        Ok(self
            .db
            .review_extension_permissions(request, clock, redactor)?)
    }

    pub fn get_extension_review(
        &self,
        project_id: &str,
        key: &ExtensionKey<'_>,
    ) -> Result<Option<ExtensionReviewRecord>, OrchestratorError> {
        Ok(self.db.get_extension_review(project_id, key)?)
    }

    pub fn activate_extension(
        &mut self,
        request: &ExtensionActivationRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionActivationRecord, OrchestratorError> {
        Ok(self.db.activate_extension(request, clock, redactor)?)
    }

    pub fn deactivate_extension(
        &mut self,
        change: &ExtensionScopeChange<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionActivationRecord, OrchestratorError> {
        Ok(self.db.deactivate_extension(change, clock, redactor)?)
    }

    pub fn revoke_extension(
        &mut self,
        change: &ExtensionScopeChange<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionActivationRecord, OrchestratorError> {
        Ok(self.db.revoke_extension(change, clock, redactor)?)
    }

    pub fn list_extension_activations(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionActivationRecord>, OrchestratorError> {
        Ok(self.db.list_extension_activations(project_id, limit)?)
    }

    pub fn list_extension_catalog(
        &self,
        context: &ScopeContext,
        filter: &CatalogFilter,
    ) -> Result<Vec<CatalogEntry>, OrchestratorError> {
        Ok(self.db.list_extension_catalog(context, filter)?)
    }

    pub fn extension_exposure(
        &self,
        context: &ScopeContext,
        filter: &CatalogFilter,
    ) -> Result<ExposureProjection, OrchestratorError> {
        Ok(self.db.extension_exposure(context, filter)?)
    }

    pub fn load_extension_instructions(
        &mut self,
        context: &ScopeContext,
        key: &ExtensionKey<'_>,
        actor: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionInstructions, OrchestratorError> {
        Ok(self
            .db
            .load_extension_instructions(context, key, actor, clock, redactor)?)
    }

    pub fn list_extension_audit(
        &self,
        project_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<ExtensionAuditRecord>, OrchestratorError> {
        Ok(self.db.list_extension_audit(project_id, after_seq, limit)?)
    }

    pub fn list_extension_host_audit(
        &self,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<ExtensionAuditRecord>, OrchestratorError> {
        Ok(self.db.list_extension_host_audit(after_seq, limit)?)
    }

    pub fn has_extension_schema(&self) -> Result<bool, OrchestratorError> {
        Ok(self.db.has_extension_schema()?)
    }

    pub fn delete_project_extensions(
        &mut self,
        request: &ExtensionProjectDeletion<'_>,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionDeletionOutcome, OrchestratorError> {
        Ok(self.db.delete_project_extensions(request, redactor)?)
    }
}
