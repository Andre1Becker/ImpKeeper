//! WP02-backed read-only verification of extension approval references.
//!
//! The storage extensions module stays free of the security crate: it builds a
//! pure canonical [`ExtensionApprovalBinding`] from validated material fields
//! and calls the injected [`ExtensionApprovalVerifier`]. This module is the
//! trusted-host implementation over the WP02 [`ApprovalStore`]. Verification is
//! read-only: it never consumes, expires, invalidates or otherwise mutates an
//! approval.

use impkeeper_extensions::approval::{
    EXTENSION_APPROVAL_TASK_LABEL, EXTENSION_APPROVAL_TOOL, ExtensionApprovalBinding,
    ExtensionApprovalVerifier,
};
use impkeeper_security::approvals::{ApprovalScope, ApprovalStatus, ApprovalStore};
use impkeeper_security::policy::RiskTier;

/// Trusted-host authority context for extension operations that present an
/// approval reference.
pub struct ExtensionAuthority<'a> {
    pub approvals: &'a ApprovalStore,
}

impl<'a> ExtensionAuthority<'a> {
    pub fn new(approvals: &'a ApprovalStore) -> Self {
        Self { approvals }
    }
}

/// Builds the exact WP02 approval scope a host must submit and approve for an
/// extension operation binding.
pub fn extension_approval_scope(binding: &ExtensionApprovalBinding) -> ApprovalScope {
    ApprovalScope {
        project_id: binding.project_id.clone(),
        task_id: EXTENSION_APPROVAL_TASK_LABEL.to_string(),
        tool: EXTENSION_APPROVAL_TOOL.to_string(),
        operation: binding.operation.to_string(),
        target: binding.target.clone(),
        parameters: binding.parameters.clone(),
        credential_scope: binding.credential_scope.clone(),
        risk: RiskTier::R3Sensitive,
    }
}

impl ExtensionApprovalVerifier for ExtensionAuthority<'_> {
    fn verify_extension_approval(
        &self,
        approval_ref: &str,
        binding: &ExtensionApprovalBinding,
        now_unix_seconds: i64,
    ) -> Result<(), &'static str> {
        let Some(approval) = self.approvals.get(approval_ref) else {
            return Err("extension_approval_missing");
        };
        if approval.scope.project_id != binding.project_id {
            return Err("extension_approval_denied");
        }
        let expected = extension_approval_scope(binding);
        if approval.scope.request_hash() != expected.request_hash() {
            return Err("extension_approval_mismatch");
        }
        let expired = approval
            .expires_at
            .is_some_and(|expires_at| now_unix_seconds >= expires_at);
        match &approval.status {
            ApprovalStatus::Approved { .. } => {
                if expired {
                    Err("extension_approval_expired")
                } else if self
                    .approvals
                    .is_stale_against_emergency_stop(approval.created_at)
                    // A watermark that cannot be read fails closed.
                    .unwrap_or(true)
                {
                    // ADR 0160: authority from before the latest stop.
                    Err("extension_approval_invalidated")
                } else {
                    Ok(())
                }
            }
            ApprovalStatus::Pending => Err("extension_approval_pending"),
            ApprovalStatus::Denied { .. } => Err("extension_approval_denied"),
            ApprovalStatus::Invalidated { .. } => Err("extension_approval_invalidated"),
            ApprovalStatus::Expired { .. } => Err("extension_approval_expired"),
            ApprovalStatus::Consumed { .. } => Err("extension_approval_consumed"),
        }
    }
}
