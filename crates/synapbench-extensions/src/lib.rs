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

/// Highest extension contract version this crate can validate manifests for.
/// The storage crate asserts it equals `synapbench_core::EXTENSION_CONTRACT_VERSION`.
pub const SUPPORTED_EXTENSION_CONTRACT_VERSION: u32 = 2;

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
