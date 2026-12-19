//! Lazy extension catalog and exposure projection.
//!
//! The catalog holds metadata and estimated context overhead only: it never
//! carries instruction bodies, file contents or manifests. The exposure
//! projection is the only structure meant to reach model context and lists
//! only active, in-scope, relevant extensions with their declared tool names
//! (names only, never executed).
//!
//! Token estimate rule (documented, deterministic, local): one token per four
//! bytes, rounded up; zero bytes estimate zero tokens. It is an estimate, not
//! a provider measurement.

use crate::manifest::{ExtensionType, Manifest, SemVer};
use crate::scope::Availability;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InstallScope {
    Global,
    Project,
}

impl InstallScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "global" => Some(Self::Global),
            "project" => Some(Self::Project),
            _ => None,
        }
    }
}

/// Install-level state. Activation is recorded separately; `Disabled` is
/// reserved and refused by every activation, load and exposure path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InstallState {
    InstalledDisabled,
    Disabled,
}

impl InstallState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InstalledDisabled => "installed_disabled",
            Self::Disabled => "disabled",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "installed_disabled" => Some(Self::InstalledDisabled),
            "disabled" => Some(Self::Disabled),
            _ => None,
        }
    }
}

/// Fixed label naming the token-estimate basis in catalogs and scenarios.
pub const TOKEN_ESTIMATE_BASIS: &str = "estimate_bytes_div_4";

/// One token per four bytes, rounded up; zero bytes estimate zero tokens.
pub fn estimate_tokens(bytes: usize) -> u32 {
    u32::try_from(bytes.div_ceil(4)).unwrap_or(u32::MAX)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogMetadata {
    pub extension_id: String,
    pub version: SemVer,
    pub extension_type: ExtensionType,
    pub name: String,
    pub description: String,
    pub install_scope: InstallScope,
    pub languages: Vec<String>,
    pub phases: Vec<String>,
    pub roles: Vec<String>,
    pub tool_names: Vec<String>,
    /// Estimated tokens of the catalog metadata itself.
    pub estimated_metadata_tokens: u32,
    /// Estimated tokens of the instruction body if it were loaded (a number
    /// only: the body is not part of the catalog).
    pub estimated_instruction_tokens: u32,
}

impl CatalogMetadata {
    pub fn from_manifest(
        manifest: &Manifest,
        install_scope: InstallScope,
        instruction_bytes: usize,
    ) -> Self {
        let metadata_bytes = manifest.id.len()
            + manifest.version.to_string().len()
            + manifest.extension_type.as_str().len()
            + manifest.name.len()
            + manifest.description.len();
        Self {
            extension_id: manifest.id.clone(),
            version: manifest.version,
            extension_type: manifest.extension_type,
            name: manifest.name.clone(),
            description: manifest.description.clone(),
            install_scope,
            languages: manifest.activation.languages.clone(),
            phases: manifest.activation.phases.clone(),
            roles: manifest.activation.roles.clone(),
            tool_names: manifest.tools.clone(),
            estimated_metadata_tokens: estimate_tokens(metadata_bytes),
            estimated_instruction_tokens: estimate_tokens(instruction_bytes),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogCandidate {
    pub metadata: CatalogMetadata,
    pub state: InstallState,
    pub availability: Availability,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    pub metadata: CatalogMetadata,
    pub state: InstallState,
    pub availability: Availability,
}

/// Catalog and exposure filter. Empty or absent criteria match everything.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CatalogFilter {
    pub extension_type: Option<ExtensionType>,
    pub language: Option<String>,
    pub phase: Option<String>,
    pub role: Option<String>,
    /// Explicit request names. When non-empty only these extension ids are
    /// selected (language, phase and role are then not consulted).
    pub requested_names: Vec<String>,
    /// Catalog only: keep entries that are active for the context.
    pub only_active: bool,
}

fn list_matches(declared: &[String], wanted: &Option<String>) -> bool {
    match wanted {
        None => true,
        Some(value) => declared.is_empty() || declared.iter().any(|item| item == value),
    }
}

/// Relevance of an extension's metadata for a filter. A declared filter list
/// that is empty means "relevant for any value".
pub fn is_relevant(metadata: &CatalogMetadata, filter: &CatalogFilter) -> bool {
    if let Some(wanted_type) = filter.extension_type
        && metadata.extension_type != wanted_type
    {
        return false;
    }
    if !filter.requested_names.is_empty() {
        return filter
            .requested_names
            .iter()
            .any(|name| name == &metadata.extension_id);
    }
    list_matches(&metadata.languages, &filter.language)
        && list_matches(&metadata.phases, &filter.phase)
        && list_matches(&metadata.roles, &filter.role)
}

fn sort_key(metadata: &CatalogMetadata) -> (String, SemVer, InstallScope) {
    (
        metadata.extension_id.clone(),
        metadata.version,
        metadata.install_scope,
    )
}

/// Filters candidates into metadata-only catalog entries ordered by
/// extension id, version and install scope.
pub fn filter_catalog(
    candidates: &[CatalogCandidate],
    filter: &CatalogFilter,
) -> Vec<CatalogEntry> {
    let mut entries: Vec<CatalogEntry> = candidates
        .iter()
        .filter(|candidate| is_relevant(&candidate.metadata, filter))
        .filter(|candidate| !filter.only_active || candidate.availability == Availability::Active)
        .map(|candidate| CatalogEntry {
            metadata: candidate.metadata.clone(),
            state: candidate.state,
            availability: candidate.availability,
        })
        .collect();
    entries.sort_by_key(|entry| sort_key(&entry.metadata));
    entries
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExposureItem {
    pub extension_id: String,
    pub version: SemVer,
    pub extension_type: ExtensionType,
    pub install_scope: InstallScope,
    /// Declared tool names only; never executed.
    pub tool_names: Vec<String>,
    /// Estimated tokens: metadata plus instructions plus tool names.
    pub estimated_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExposureProjection {
    pub items: Vec<ExposureItem>,
    pub total_estimated_tokens: u32,
}

/// Lists only active, relevant, activatable extensions of an enabled-able
/// install; inactive, denied, disabled and irrelevant ones are excluded.
pub fn project_exposure(
    candidates: &[CatalogCandidate],
    filter: &CatalogFilter,
) -> ExposureProjection {
    let mut items: Vec<ExposureItem> = candidates
        .iter()
        .filter(|candidate| {
            candidate.availability == Availability::Active
                && candidate.state == InstallState::InstalledDisabled
                && candidate.metadata.extension_type.is_activatable()
                && is_relevant(&candidate.metadata, filter)
        })
        .map(|candidate| {
            let metadata = &candidate.metadata;
            let tool_bytes: usize = metadata.tool_names.iter().map(String::len).sum();
            let estimated_tokens = metadata
                .estimated_metadata_tokens
                .saturating_add(metadata.estimated_instruction_tokens)
                .saturating_add(estimate_tokens(tool_bytes));
            ExposureItem {
                extension_id: metadata.extension_id.clone(),
                version: metadata.version,
                extension_type: metadata.extension_type,
                install_scope: metadata.install_scope,
                tool_names: metadata.tool_names.clone(),
                estimated_tokens,
            }
        })
        .collect();
    items.sort_by(|a, b| {
        (a.extension_id.as_str(), a.version, a.install_scope).cmp(&(
            b.extension_id.as_str(),
            b.version,
            b.install_scope,
        ))
    });
    let total_estimated_tokens = items
        .iter()
        .fold(0u32, |sum, item| sum.saturating_add(item.estimated_tokens));
    ExposureProjection {
        items,
        total_estimated_tokens,
    }
}
