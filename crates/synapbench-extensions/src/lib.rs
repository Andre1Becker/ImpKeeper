//! WP09 extension manager engine: strict extension manifest validation, the
//! package snapshot with a deterministic integrity digest, the permission
//! vocabulary and order-independent permission-set digest, a strict in-house
//! `SKILL.md` frontmatter subset parser, the scope model with
//! narrower-cannot-weaken resolution, the lazy metadata catalog and the
//! exposure projection.
//!
//! The crate is pure and fixture-only: it spawns no process, opens no network
//! connection, reads no file or package content from disk (packages arrive as
//! in-memory snapshots), reads no ambient clock and executes nothing from a
//! package. Instruction bodies are data and are never interpreted.

use thiserror::Error;

pub mod catalog;
pub mod frontmatter;
pub mod lockfile;
pub mod manifest;
pub mod package;
pub mod scope;
pub mod worker;

pub use lockfile::{
    LOCKFILE_SCHEMA_VERSION, LockDependency, LockEntry, Lockfile, MAX_LOCK_DEPENDENCIES,
    MAX_LOCK_ENTRIES, MAX_LOCKFILE_BYTES, MAX_REVISION_CHARS, PermissionDiff, check_dependencies,
    dependency_diff, is_update_candidate, parse_lockfile, permission_diff, platform_compatible,
};

pub use catalog::{
    CatalogCandidate, CatalogEntry, CatalogFilter, CatalogMetadata, ExposureItem,
    ExposureProjection, InstallScope, InstallState, TOKEN_ESTIMATE_BASIS, estimate_tokens,
    filter_catalog, is_relevant, project_exposure,
};
pub use frontmatter::{
    FRONTMATTER_ALLOWED_KEYS, MAX_FRONTMATTER_BYTES, MAX_FRONTMATTER_LINES, SkillFrontmatter,
    parse_frontmatter, parse_skill_md, split_skill_md,
};
pub use manifest::{
    ActivationFilters, Compatibility, Dependency, ENTRY_POINT_KIND_ORDER, EXTENSION_TYPE_ORDER,
    EntryPoint, EntryPointKind, ExtensionType, MANIFEST_SCHEMA_VERSION, MAX_CONFIG_KEYS,
    MAX_CREDENTIALS, MAX_DEPENDENCIES, MAX_ENTRY_POINTS, MAX_FILTER_VALUES, MAX_MANIFEST_BYTES,
    MAX_PERMISSIONS, MAX_TOOLS, Manifest, ORIGIN_KIND_ORDER, OriginKind, PERMISSION_KIND_ORDER,
    PERSISTENCE_ORDER, PLATFORM_ORDER, PermissionKind, PermissionRequest, Persistence, Platform,
    ResourceLimits, SemVer, canonical_json, is_extension_id, is_host_token, is_name_token,
    is_permission_target, parse_manifest, parse_manifest_value, validate_relative_path,
};
pub use package::{
    FILE_KIND_ORDER, FileEntry, FileKind, MAX_BODY_BYTES, MAX_FILE_BYTES, MAX_PACKAGE_BYTES,
    MAX_PACKAGE_FILES, MAX_SNAPSHOT_BYTES, PackageSnapshot, SKILL_FILE_PATH, ValidatedPackage,
    compute_integrity_digest, compute_permission_digest, content_sha256, parse_package_snapshot,
    validate_package,
};
pub use scope::{
    ACTIVATION_STATE_ORDER, ActivationState, Availability, SCOPE_KIND_ORDER, ScopeContext,
    ScopeKind, ScopeRef, ScopeRule, check_activation_allowed, resolve_availability,
    validate_activation_scope,
};

pub use worker::{
    ActivationKind, LoopbackEndpoint, MAX_MCP_ARGUMENTS_BYTES, MAX_MCP_TOOL_NAME_CHARS,
    MAX_TRANSPORT_REF_CHARS, MAX_WORKER_CONFIG_KEYS, MAX_WORKER_CREDENTIAL_NAMES,
    MAX_WORKER_ENV_NAMES, MAX_WORKER_INPUT_NAME_CHARS, MAX_WORKER_INPUT_TOTAL_BYTES,
    MAX_WORKER_INPUT_VALUE_BYTES, MAX_WORKER_INPUTS, MAX_WORKER_TIMEOUT_SECONDS, MCP_CALL_OUTCOMES,
    MCP_CALL_REASONS, MCP_HEALTH_OUTCOMES, MCP_HEALTH_REASONS, WORKER_ELIGIBLE_TYPES,
    WORKER_OUTCOMES, WORKER_REASONS, WorkerInput, input_names, is_mcp_type, is_worker_type,
    manifest_activation_kind, mcp_entry_point, parse_loopback_endpoint, validate_mcp_arguments,
    validate_mcp_call_completion, validate_mcp_health_completion, validate_mcp_permission,
    validate_mcp_timeout, validate_mcp_tool_name, validate_mcp_transport,
    validate_worker_completion, validate_worker_config_keys, validate_worker_credential_names,
    validate_worker_entry, validate_worker_env_names, validate_worker_inputs,
    validate_worker_timeout, worker_entry_point, worker_input_digest, worker_payload_json,
    worker_timeout_cap,
};

/// Highest extension contract version this crate can validate manifests for.
/// The storage crate asserts it equals `synapbench_core::EXTENSION_CONTRACT_VERSION`.
pub const SUPPORTED_EXTENSION_CONTRACT_VERSION: u32 = 3;

/// Fixed rule-violation labels exported across the extension boundary.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ExtensionError {
    #[error("extension rule violation: {0}")]
    Rule(&'static str),
}

impl ExtensionError {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Rule(label) => label,
        }
    }
}

pub(crate) fn rule(label: &'static str) -> ExtensionError {
    ExtensionError::Rule(label)
}
