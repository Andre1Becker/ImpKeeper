//! Pure canonical approval bindings for WP09 extension operations.
//!
//! The WP02 approval store holds immutable approval scopes keyed by their
//! canonical hash. Every extension operation that presents an approval
//! reference builds one deterministic binding here from its validated material
//! fields; the trusted host turns it into a WP02 `ApprovalScope` and verifies
//! the stored approval read-only. This module is pure: it reads no clock, no
//! file, no network and no process and never touches approval state.

use serde_json::{Value, json};

/// Reserved approval tool label for every extension operation.
pub const EXTENSION_APPROVAL_TOOL: &str = "extension";
/// Reserved approval task label for every extension operation.
pub const EXTENSION_APPROVAL_TASK_LABEL: &str = "extension";

pub const EXTENSION_APPROVAL_OPERATION_REVIEW_PERMISSIONS: &str = "extension.review_permissions";
pub const EXTENSION_APPROVAL_OPERATION_ACTIVATE: &str = "extension.activate";
pub const EXTENSION_APPROVAL_OPERATION_DELETE_PROJECT: &str = "extension.delete_project";
pub const EXTENSION_APPROVAL_OPERATION_WRITE_LOCKFILE: &str = "extension.write_lockfile";
pub const EXTENSION_APPROVAL_OPERATION_ROLLBACK_LOCKFILE: &str = "extension.rollback_lockfile";
pub const EXTENSION_APPROVAL_OPERATION_WORKER_RUN: &str = "extension.worker_run";
pub const EXTENSION_APPROVAL_OPERATION_MCP_REGISTER: &str = "extension.mcp_register";
pub const EXTENSION_APPROVAL_OPERATION_MCP_HEALTH: &str = "extension.mcp_health";
pub const EXTENSION_APPROVAL_OPERATION_MCP_CALL: &str = "extension.mcp_call";

/// Every fixed verification label a host verifier may return for a failed
/// extension approval check.
pub const EXTENSION_APPROVAL_VERIFICATION_LABELS: [&str; 7] = [
    "extension_approval_missing",
    "extension_approval_denied",
    "extension_approval_mismatch",
    "extension_approval_pending",
    "extension_approval_expired",
    "extension_approval_invalidated",
    "extension_approval_consumed",
];

/// Deterministic material binding of one approval reference to one extension
/// operation. The host converts it into an exact WP02 approval scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionApprovalBinding {
    pub project_id: String,
    pub operation: &'static str,
    pub target: String,
    pub parameters: Value,
    pub credential_scope: Vec<String>,
}

/// Read-only WP02-backed verification boundary passed to the extension
/// storage entry points. Returns a fixed label on failure and `Ok(())` only
/// when the stored approval is approved, unexpired and bound to the exact
/// scope; it never consumes or mutates approval state.
pub trait ExtensionApprovalVerifier {
    fn verify_extension_approval(
        &self,
        approval_ref: &str,
        binding: &ExtensionApprovalBinding,
        now_unix_seconds: i64,
    ) -> Result<(), &'static str>;
}

fn extension_target(extension_id: &str, version: &str) -> String {
    format!("{extension_id}@{version}")
}

pub fn review_approval_binding(
    project_id: &str,
    extension_id: &str,
    version: &str,
    install_scope: &str,
    permission_digest: &str,
) -> ExtensionApprovalBinding {
    ExtensionApprovalBinding {
        project_id: project_id.to_string(),
        operation: EXTENSION_APPROVAL_OPERATION_REVIEW_PERMISSIONS,
        target: extension_target(extension_id, version),
        parameters: json!({
            "extension_id": extension_id,
            "version": version,
            "install_scope": install_scope,
            "permission_digest": permission_digest,
        }),
        credential_scope: Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn activation_approval_binding(
    project_id: &str,
    extension_id: &str,
    version: &str,
    install_scope: &str,
    scope_kind: &str,
    scope_id: &str,
    permission_digest: &str,
) -> ExtensionApprovalBinding {
    ExtensionApprovalBinding {
        project_id: project_id.to_string(),
        operation: EXTENSION_APPROVAL_OPERATION_ACTIVATE,
        target: extension_target(extension_id, version),
        parameters: json!({
            "extension_id": extension_id,
            "version": version,
            "install_scope": install_scope,
            "scope_kind": scope_kind,
            "scope_id": scope_id,
            "permission_digest": permission_digest,
        }),
        credential_scope: Vec::new(),
    }
}

pub fn project_deletion_approval_binding(project_id: &str) -> ExtensionApprovalBinding {
    ExtensionApprovalBinding {
        project_id: project_id.to_string(),
        operation: EXTENSION_APPROVAL_OPERATION_DELETE_PROJECT,
        target: project_id.to_string(),
        parameters: json!({ "project_id": project_id }),
        credential_scope: Vec::new(),
    }
}

pub fn lockfile_write_approval_binding(
    project_id: &str,
    revision_digest: &str,
) -> ExtensionApprovalBinding {
    ExtensionApprovalBinding {
        project_id: project_id.to_string(),
        operation: EXTENSION_APPROVAL_OPERATION_WRITE_LOCKFILE,
        target: "extensions.lock".to_string(),
        parameters: json!({ "revision_digest": revision_digest }),
        credential_scope: Vec::new(),
    }
}

pub fn lockfile_rollback_approval_binding(
    project_id: &str,
    to_revision: u32,
) -> ExtensionApprovalBinding {
    ExtensionApprovalBinding {
        project_id: project_id.to_string(),
        operation: EXTENSION_APPROVAL_OPERATION_ROLLBACK_LOCKFILE,
        target: "extensions.lock".to_string(),
        parameters: json!({ "to_revision": to_revision }),
        credential_scope: Vec::new(),
    }
}

pub struct WorkerRunApprovalInput<'a> {
    pub project_id: &'a str,
    pub extension_id: &'a str,
    pub version: &'a str,
    pub install_scope: &'a str,
    pub scope_kind: &'a str,
    pub scope_id: &'a str,
    pub permission_digest: &'a str,
    pub entry_point_kind: &'a str,
    pub entry_point_path: &'a str,
    pub input_digest: &'a str,
    pub env_names: &'a [String],
    pub credential_names: &'a [String],
    pub config_keys: &'a [String],
    pub timeout_seconds: u32,
}

fn sorted_names(names: &[String]) -> Vec<String> {
    let mut sorted = names.to_vec();
    sorted.sort();
    sorted
}

pub fn worker_run_approval_binding(input: WorkerRunApprovalInput<'_>) -> ExtensionApprovalBinding {
    let env_names = sorted_names(input.env_names);
    let credential_names = sorted_names(input.credential_names);
    let config_keys = sorted_names(input.config_keys);
    ExtensionApprovalBinding {
        project_id: input.project_id.to_string(),
        operation: EXTENSION_APPROVAL_OPERATION_WORKER_RUN,
        target: extension_target(input.extension_id, input.version),
        parameters: json!({
            "extension_id": input.extension_id,
            "version": input.version,
            "install_scope": input.install_scope,
            "scope_kind": input.scope_kind,
            "scope_id": input.scope_id,
            "permission_digest": input.permission_digest,
            "entry_point_kind": input.entry_point_kind,
            "entry_point_path": input.entry_point_path,
            "input_digest": input.input_digest,
            "env_names": env_names,
            "credential_names": credential_names,
            "config_keys": config_keys,
            "timeout_seconds": input.timeout_seconds,
        }),
        credential_scope: credential_names,
    }
}

pub struct McpRegisterApprovalInput<'a> {
    pub project_id: &'a str,
    pub extension_id: &'a str,
    pub version: &'a str,
    pub install_scope: &'a str,
    pub server_id: &'a str,
    pub transport_kind: &'a str,
    pub transport_ref: &'a str,
    pub timeout_seconds: u32,
}

pub fn mcp_register_approval_binding(
    input: McpRegisterApprovalInput<'_>,
) -> ExtensionApprovalBinding {
    ExtensionApprovalBinding {
        project_id: input.project_id.to_string(),
        operation: EXTENSION_APPROVAL_OPERATION_MCP_REGISTER,
        target: extension_target(input.extension_id, input.version),
        parameters: json!({
            "extension_id": input.extension_id,
            "version": input.version,
            "install_scope": input.install_scope,
            "server_id": input.server_id,
            "transport_kind": input.transport_kind,
            "transport_ref": input.transport_ref,
            "timeout_seconds": input.timeout_seconds,
        }),
        credential_scope: Vec::new(),
    }
}

pub struct McpAccessApprovalInput<'a> {
    pub project_id: &'a str,
    pub extension_id: &'a str,
    pub version: &'a str,
    pub install_scope: &'a str,
    pub permission_digest: &'a str,
    pub server_id: &'a str,
    pub transport_kind: &'a str,
    pub transport_ref: &'a str,
    pub timeout_seconds: u32,
}

pub fn mcp_health_approval_binding(input: McpAccessApprovalInput<'_>) -> ExtensionApprovalBinding {
    ExtensionApprovalBinding {
        project_id: input.project_id.to_string(),
        operation: EXTENSION_APPROVAL_OPERATION_MCP_HEALTH,
        target: input.server_id.to_string(),
        parameters: json!({
            "extension_id": input.extension_id,
            "version": input.version,
            "install_scope": input.install_scope,
            "permission_digest": input.permission_digest,
            "server_id": input.server_id,
            "transport_kind": input.transport_kind,
            "transport_ref": input.transport_ref,
            "timeout_seconds": input.timeout_seconds,
        }),
        credential_scope: Vec::new(),
    }
}

pub struct McpCallApprovalInput<'a> {
    pub project_id: &'a str,
    pub extension_id: &'a str,
    pub version: &'a str,
    pub install_scope: &'a str,
    pub permission_digest: &'a str,
    pub server_id: &'a str,
    pub transport_kind: &'a str,
    pub transport_ref: &'a str,
    pub timeout_seconds: u32,
    pub tool_name: &'a str,
    pub arguments_digest: &'a str,
}

pub fn mcp_call_approval_binding(input: McpCallApprovalInput<'_>) -> ExtensionApprovalBinding {
    ExtensionApprovalBinding {
        project_id: input.project_id.to_string(),
        operation: EXTENSION_APPROVAL_OPERATION_MCP_CALL,
        target: input.server_id.to_string(),
        parameters: json!({
            "extension_id": input.extension_id,
            "version": input.version,
            "install_scope": input.install_scope,
            "permission_digest": input.permission_digest,
            "server_id": input.server_id,
            "transport_kind": input.transport_kind,
            "transport_ref": input.transport_ref,
            "timeout_seconds": input.timeout_seconds,
            "tool_name": input.tool_name,
            "arguments_digest": input.arguments_digest,
        }),
        credential_scope: Vec::new(),
    }
}
