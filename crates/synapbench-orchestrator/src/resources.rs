//! Named-resource fenced lease wrappers over the storage boundary: acquire,
//! renew, release and project-scoped listing for exclusive/shared resources.

use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_storage::{
    LeaseProof, ResourceAcquireOutcome, ResourceAcquireRequest, ResourceKind, ResourceLease,
    ResourceReleaseRequest, ResourceRenewRequest,
};

use crate::{Orchestrator, OrchestratorError};

impl Orchestrator {
    pub fn acquire_resource_lease(
        &mut self,
        request: &ResourceAcquireRequest<'_>,
        proof: LeaseProof<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ResourceAcquireOutcome, OrchestratorError> {
        Ok(self
            .db
            .acquire_resource_lease(request, proof, clock, redactor)?)
    }

    pub fn renew_resource_lease(
        &mut self,
        request: &ResourceRenewRequest<'_>,
        proof: LeaseProof<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ResourceLease, OrchestratorError> {
        Ok(self
            .db
            .renew_resource_lease(request, proof, clock, redactor)?)
    }

    pub fn release_resource_lease(
        &mut self,
        request: &ResourceReleaseRequest<'_>,
        proof: LeaseProof<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ResourceLease, OrchestratorError> {
        Ok(self
            .db
            .release_resource_lease(request, proof, clock, redactor)?)
    }

    pub fn list_resource_leases(
        &self,
        project_id: &str,
        kind: ResourceKind,
        name: &str,
    ) -> Result<Vec<ResourceLease>, OrchestratorError> {
        Ok(self.db.list_resource_leases(project_id, kind, name)?)
    }
}
