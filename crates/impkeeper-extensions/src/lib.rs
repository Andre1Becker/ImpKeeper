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

pub mod approval;
pub mod catalog;
pub mod frontmatter;
pub mod hook;
pub mod lockfile;
pub mod manifest;
pub mod package;
pub mod provenance;
pub mod registry;
pub mod scope;
pub mod telemetry;
pub mod template;
pub mod worker;
pub mod workflow;

pub use hook::{
    HOOK_DECISIONS, HOOK_EVENT_KIND_ORDER, HOOK_OUTCOME_ORDER, HOOK_SCHEMA_VERSION, HookAction,
    HookActionKind, HookDecision, HookDefinition, HookEvaluation, HookEventKind, HookFailureMode,
    HookMode, HookOutcome, MAX_HOOK_ACTIONS, MAX_HOOK_DEFINITION_BYTES, MAX_HOOK_DURATION_MS,
    MAX_HOOK_FILTER_VALUES, MAX_HOOK_INVOCATIONS, MAX_HOOK_PRIORITY, MAX_HOOK_TIMEOUT_MS,
    aggregate_hook_decision, evaluate_hook, matches_hook_event, order_hooks, parse_hook_definition,
};

pub use template::{
    AgentTemplateDefinition, MAX_TEMPLATE_BUDGET_UNITS, MAX_TEMPLATE_DEFINITION_BYTES,
    MAX_TEMPLATE_DELEGATIONS, MAX_TEMPLATE_LIST, MAX_TEMPLATE_OUTPUT_BYTES,
    MAX_TEMPLATE_PERMISSIONS, MAX_TEMPLATE_RUNTIME_SECONDS, MAX_TEMPLATE_STRING_CHARS,
    MAX_TEMPLATE_TEXT_CHARS, MAX_TEMPLATE_TOKENS, MAX_TEMPLATE_TOOLS, RouteMode,
    TEMPLATE_SCHEMA_VERSION, TemplateContext, TemplateDelegation, TemplateEffort, TemplateOutput,
    TemplateOutputFormat, TemplateResourceLimits, TemplateRouting, instantiate_descriptor,
    parse_agent_template,
};

pub use workflow::{
    ATTEMPT_OUTCOMES, ExpandedNode, ExpandedPlan, MAX_WORKFLOW_BUDGET_UNITS,
    MAX_WORKFLOW_CONCURRENCY, MAX_WORKFLOW_DEFINITION_BYTES, MAX_WORKFLOW_NODE_BUDGET_UNITS,
    MAX_WORKFLOW_NODE_ID_CHARS, MAX_WORKFLOW_NODES, MAX_WORKFLOW_PARAMETER_VALUES_BYTES,
    MAX_WORKFLOW_PARAMETERS, MAX_WORKFLOW_RETRIES, MAX_WORKFLOW_STRING_LENGTH,
    MAX_WORKFLOW_SUBWORKFLOW_DEPTH, ParameterKind, ResolvedParameters, WORKFLOW_NODE_STATES,
    WORKFLOW_PARAMETER_DIGEST_TAG, WORKFLOW_RUN_STATES, WORKFLOW_SCHEMA_VERSION, WorkflowCondition,
    WorkflowDefinition, WorkflowNode, WorkflowNodeKind, WorkflowParameter, evaluate_condition,
    expand_workflow_plan, is_terminal_node_state, is_terminal_run_state, node_blocks_dependency,
    node_satisfies_dependency, parse_workflow_definition, resolve_workflow_parameters,
    validate_attempt_outcome, workflow_outcome, workflow_parameters_digest,
};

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
    compute_integrity_digest, compute_permission_digest, content_sha256, file_kind_for_path,
    parse_package_snapshot, validate_package,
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
    WORKER_OUTCOMES, WORKER_REASONS, WorkerInput, hook_entry_point, input_names, is_mcp_type,
    is_worker_type, manifest_activation_kind, mcp_entry_point, parse_loopback_endpoint,
    template_entry_point, validate_mcp_arguments, validate_mcp_call_completion,
    validate_mcp_health_completion, validate_mcp_permission, validate_mcp_timeout,
    validate_mcp_tool_name, validate_mcp_transport, validate_worker_completion,
    validate_worker_config_keys, validate_worker_credential_names, validate_worker_entry,
    validate_worker_env_names, validate_worker_inputs, validate_worker_timeout, worker_entry_point,
    worker_input_digest, worker_payload_json, worker_timeout_cap, workflow_entry_point,
};

pub use provenance::{
    ADVISORY_KIND_ORDER, ADVISORY_SCHEMA_VERSION, ADVISORY_SEVERITY_ORDER, AdvisoryDefinition,
    AdvisoryKind, AdvisorySeverity, COMPATIBILITY_LABEL_ORDER, COMPATIBILITY_SCHEMA_VERSION,
    COMPATIBILITY_TARGET_ORDER, CompatibilityAssessment, CompatibilityComponent,
    CompatibilityComponents, CompatibilityLabel, CompatibilityTarget, MAX_ADVISORY_BYTES,
    MAX_ADVISORY_ID_CHARS, MAX_ADVISORY_ISSUER_CHARS, MAX_ADVISORY_REASON_CHARS,
    MAX_COMPATIBILITY_ASSESSMENT_BYTES, MAX_COMPATIBILITY_NOTE_CHARS, MAX_EVIDENCE_REF_CHARS,
    MAX_LICENSE_CHARS, MAX_PROVENANCE_BYTES, MAX_PROVENANCE_DEPENDENCIES,
    MAX_PROVENANCE_REVISION_CHARS, MAX_PUBLISHER_CHARS, MAX_SIGNATURES, MAX_SIGNER_CHARS,
    MAX_SOURCE_REF_CHARS, MAX_TARGET_VERSION_CHARS, PROVENANCE_SCHEMA_VERSION,
    PROVENANCE_SOURCE_KIND_ORDER, ProvenanceDefinition, ProvenanceDependency, ProvenanceSource,
    ProvenanceSourceKind, TRUST_CLASS_ORDER, TrustClass, aggregate_compatibility_label,
    effective_trust_class, parse_advisory, parse_compatibility_assessment, parse_provenance,
};

pub use registry::{
    MAX_CONTEXT_OVERHEAD_TOKENS, MAX_DEV_MOCK_PROVIDERS, MAX_DEV_SESSION_ID_CHARS,
    MAX_DEV_SYNTHETIC_CREDENTIALS, MAX_REGISTRY_DEPENDENCIES, MAX_REGISTRY_ENTRY_BYTES,
    MAX_REGISTRY_PERMISSIONS, MAX_REGISTRY_RELEASE_VERSIONS, MAX_REGISTRY_SIZE_BYTES,
    MAX_REGISTRY_TOOLS, MAX_SDK_CAPABILITIES, MAX_SDK_DESCRIPTOR_BYTES,
    REGISTRY_ENTRY_SCHEMA_VERSION, RegistryDependency, RegistryEntryDefinition,
    SDK_CAPABILITY_ORDER, SDK_DESCRIPTOR_SCHEMA_VERSION, SDK_KIND_ORDER, SdkDescriptorDefinition,
    SdkKind, is_dev_session_id, parse_registry_entry, parse_sdk_descriptor,
    validate_dev_session_lists,
};

pub use telemetry::{
    EXTENSION_TELEMETRY_KIND_ORDER, EXTENSION_TELEMETRY_LABEL_ORDER,
    EXTENSION_TELEMETRY_OUTCOME_ORDER, ExtensionTelemetryDraft, ExtensionTelemetryStatus,
    ExtensionTelemetrySummary, MAX_EXTENSION_TELEMETRY_CONTEXT_TOKENS,
    MAX_EXTENSION_TELEMETRY_ITEM_COUNT, MAX_EXTENSION_TELEMETRY_TASK_CHARS,
    extension_telemetry_status, validate_extension_telemetry_draft,
};

/// Highest extension contract version this crate can validate manifests for.
/// The storage crate asserts it equals `impkeeper_core::EXTENSION_CONTRACT_VERSION`.
pub const SUPPORTED_EXTENSION_CONTRACT_VERSION: u32 = 6;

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
