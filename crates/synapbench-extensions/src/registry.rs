//! Offline staged registry catalog entries, language-independent protocol and
//! SDK descriptors, and developer-mode fixture validation helpers.
//!
//! Everything is strict deterministic data validation with exact key sets, a
//! fixed validation order and fixed `extension_registry_*`, `extension_sdk_*`
//! and `extension_dev_*` labels. Staged entries and descriptors are metadata
//! only: no network, account, package manager, process or file-read surface.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use crate::manifest::{
    ExtensionType, PermissionKind, PermissionRequest, SemVer, is_extension_id, is_host_token,
    is_name_token, is_permission_target,
};
use crate::provenance::TrustClass;
use crate::{ExtensionError, rule};

pub const REGISTRY_ENTRY_SCHEMA_VERSION: u32 = 1;
pub const MAX_REGISTRY_ENTRY_BYTES: usize = 8 * 1024;
pub const MAX_REGISTRY_DEPENDENCIES: usize = 16;
pub const MAX_REGISTRY_PERMISSIONS: usize = 32;
pub const MAX_REGISTRY_TOOLS: usize = 32;
pub const MAX_REGISTRY_RELEASE_VERSIONS: usize = 16;
pub const MAX_REGISTRY_SIZE_BYTES: u32 = 32 * 1024 * 1024;
pub const MAX_CONTEXT_OVERHEAD_TOKENS: u32 = 100_000;
pub const MAX_REGISTRY_TEXT_CHARS: usize = 512;
pub const MAX_REGISTRY_NAME_CHARS: usize = 80;
pub const MAX_REGISTRY_TOKEN_CHARS: usize = 64;

pub const SDK_DESCRIPTOR_SCHEMA_VERSION: u32 = 1;
pub const MAX_SDK_DESCRIPTOR_BYTES: usize = 4 * 1024;
pub const MAX_SDK_CAPABILITIES: usize = 10;

pub const MAX_DEV_SESSION_ID_CHARS: usize = 64;
pub const MAX_DEV_SYNTHETIC_CREDENTIALS: usize = 16;
pub const MAX_DEV_MOCK_PROVIDERS: usize = 8;

const REGISTRY_REQUIRED_KEYS: [&str; 17] = [
    "schema_version",
    "registry_source",
    "extension_id",
    "version",
    "type",
    "name",
    "description",
    "author",
    "license",
    "trust_class",
    "dependencies",
    "permissions",
    "tool_names",
    "release_versions",
    "size_bytes",
    "context_overhead_tokens",
    "requires_account",
];
const REGISTRY_DEPENDENCY_KEYS: [&str; 2] = ["id", "version"];
const REGISTRY_PERMISSION_KEYS: [&str; 2] = ["kind", "target"];

const SDK_REQUIRED_KEYS: [&str; 6] = [
    "schema_version",
    "sdk",
    "protocol_version",
    "capabilities",
    "package_name",
    "python_core_required",
];

pub const SDK_CAPABILITY_ORDER: [&str; 10] = [
    "scaffolding",
    "validation",
    "typed_schemas",
    "permission_declarations",
    "structured_logging",
    "mock_runtime",
    "testing",
    "packaging",
    "examples",
    "documentation",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryDependency {
    pub id: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryEntryDefinition {
    pub schema_version: u32,
    pub registry_source: String,
    pub extension_id: String,
    pub version: String,
    pub extension_type: ExtensionType,
    pub name: String,
    pub description: String,
    pub author: String,
    pub license: String,
    pub trust_class: TrustClass,
    pub dependencies: Vec<RegistryDependency>,
    pub permissions: Vec<PermissionRequest>,
    pub tool_names: Vec<String>,
    pub release_versions: Vec<String>,
    pub size_bytes: u32,
    pub context_overhead_tokens: u32,
    pub requires_account: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SdkKind {
    Protocol,
    TypeScript,
    Python,
    Rust,
}

pub const SDK_KIND_ORDER: [SdkKind; 4] = [
    SdkKind::Protocol,
    SdkKind::TypeScript,
    SdkKind::Python,
    SdkKind::Rust,
];

impl SdkKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Protocol => "protocol",
            Self::TypeScript => "typescript",
            Self::Python => "python",
            Self::Rust => "rust",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        SDK_KIND_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdkDescriptorDefinition {
    pub schema_version: u32,
    pub sdk: SdkKind,
    pub protocol_version: String,
    pub capabilities: Vec<String>,
    pub package_name: String,
    pub python_core_required: bool,
}

fn check_keys(
    object: &Map<String, Value>,
    required: &[&str],
    unknown_label: &'static str,
    missing_label: &'static str,
) -> Result<(), ExtensionError> {
    for key in object.keys() {
        if !required.contains(&key.as_str()) {
            return Err(rule(unknown_label));
        }
    }
    for key in required {
        if !object.contains_key(*key) {
            return Err(rule(missing_label));
        }
    }
    Ok(())
}

fn is_text(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && !value.chars().any(char::is_control)
        && value.trim() == value
}

fn is_license(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_REGISTRY_TOKEN_CHARS
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
}

fn required_str<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    label: &'static str,
) -> Result<&'a str, ExtensionError> {
    object[key].as_str().ok_or_else(|| rule(label))
}

/// Parses and validates a strict offline registry catalog entry.
pub fn parse_registry_entry(json: &str) -> Result<RegistryEntryDefinition, ExtensionError> {
    if json.len() > MAX_REGISTRY_ENTRY_BYTES {
        return Err(rule("extension_registry_size"));
    }
    let value: Value = serde_json::from_str(json).map_err(|_| rule("extension_registry_parse"))?;
    let object = value
        .as_object()
        .ok_or_else(|| rule("extension_registry_parse"))?;
    check_keys(
        object,
        &REGISTRY_REQUIRED_KEYS,
        "extension_registry_unknown_key",
        "extension_registry_missing_key",
    )?;
    let dependencies_value = object
        .get("dependencies")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_registry_field"))?;
    if dependencies_value.len() > MAX_REGISTRY_DEPENDENCIES {
        return Err(rule("extension_registry_dependency"));
    }
    for dependency in dependencies_value {
        let dependency_object = dependency
            .as_object()
            .ok_or_else(|| rule("extension_registry_field"))?;
        check_keys(
            dependency_object,
            &REGISTRY_DEPENDENCY_KEYS,
            "extension_registry_unknown_key",
            "extension_registry_missing_key",
        )?;
    }
    let permissions_value = object
        .get("permissions")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_registry_field"))?;
    if permissions_value.len() > MAX_REGISTRY_PERMISSIONS {
        return Err(rule("extension_registry_permission"));
    }
    for permission in permissions_value {
        let permission_object = permission
            .as_object()
            .ok_or_else(|| rule("extension_registry_field"))?;
        check_keys(
            permission_object,
            &REGISTRY_PERMISSION_KEYS,
            "extension_registry_unknown_key",
            "extension_registry_missing_key",
        )?;
    }
    let tool_names_value = object
        .get("tool_names")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_registry_field"))?;
    if tool_names_value.len() > MAX_REGISTRY_TOOLS {
        return Err(rule("extension_registry_tool"));
    }
    let release_versions_value = object
        .get("release_versions")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_registry_field"))?;
    if release_versions_value.len() > MAX_REGISTRY_RELEASE_VERSIONS {
        return Err(rule("extension_registry_release"));
    }

    let schema_version = object
        .get("schema_version")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| rule("extension_registry_field"))?;
    let registry_source = required_str(object, "registry_source", "extension_registry_field")?;
    let extension_id = required_str(object, "extension_id", "extension_registry_field")?;
    let version = required_str(object, "version", "extension_registry_field")?;
    let extension_type_text = required_str(object, "type", "extension_registry_field")?;
    let name = required_str(object, "name", "extension_registry_field")?;
    let description = required_str(object, "description", "extension_registry_field")?;
    let author = required_str(object, "author", "extension_registry_field")?;
    let license = required_str(object, "license", "extension_registry_field")?;
    let trust_text = required_str(object, "trust_class", "extension_registry_field")?;
    let size_bytes_value = object
        .get("size_bytes")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| rule("extension_registry_field"))?;
    let context_overhead_value = object
        .get("context_overhead_tokens")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| rule("extension_registry_field"))?;
    let requires_account = object
        .get("requires_account")
        .and_then(Value::as_bool)
        .ok_or_else(|| rule("extension_registry_field"))?;
    let tool_names = tool_names_value
        .iter()
        .map(|item| item.as_str().map(str::to_string))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| rule("extension_registry_field"))?;
    let release_versions = release_versions_value
        .iter()
        .map(|item| item.as_str().map(str::to_string))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| rule("extension_registry_field"))?;
    let mut dependencies = Vec::with_capacity(dependencies_value.len());
    for dependency in dependencies_value {
        let dependency_object = dependency
            .as_object()
            .ok_or_else(|| rule("extension_registry_field"))?;
        let id = dependency_object["id"]
            .as_str()
            .ok_or_else(|| rule("extension_registry_field"))?;
        let dependency_version = dependency_object["version"]
            .as_str()
            .ok_or_else(|| rule("extension_registry_field"))?;
        dependencies.push(RegistryDependency {
            id: id.to_string(),
            version: dependency_version.to_string(),
        });
    }
    let mut permissions = Vec::with_capacity(permissions_value.len());
    for permission in permissions_value {
        let permission_object = permission
            .as_object()
            .ok_or_else(|| rule("extension_registry_field"))?;
        let kind_text = permission_object["kind"]
            .as_str()
            .ok_or_else(|| rule("extension_registry_field"))?;
        let target = permission_object["target"]
            .as_str()
            .ok_or_else(|| rule("extension_registry_field"))?;
        let kind = PermissionKind::from_label(kind_text)
            .ok_or_else(|| rule("extension_registry_permission"))?;
        permissions.push(PermissionRequest {
            kind,
            target: target.to_string(),
        });
    }

    if schema_version != REGISTRY_ENTRY_SCHEMA_VERSION {
        return Err(rule("extension_registry_schema"));
    }
    if !is_host_token(registry_source, MAX_REGISTRY_TOKEN_CHARS) {
        return Err(rule("extension_registry_source"));
    }
    if !is_extension_id(extension_id) {
        return Err(rule("extension_registry_id"));
    }
    match SemVer::parse(version) {
        Ok(parsed) if parsed.to_string() == version => {}
        _ => return Err(rule("extension_registry_version")),
    }
    let extension_type = ExtensionType::from_label(extension_type_text)
        .ok_or_else(|| rule("extension_registry_type"))?;
    if !is_text(name, MAX_REGISTRY_NAME_CHARS) {
        return Err(rule("extension_registry_name"));
    }
    if !is_text(description, MAX_REGISTRY_TEXT_CHARS) {
        return Err(rule("extension_registry_description"));
    }
    if !is_host_token(author, MAX_REGISTRY_TOKEN_CHARS) {
        return Err(rule("extension_registry_author"));
    }
    if !is_license(license) {
        return Err(rule("extension_registry_license"));
    }
    let trust_class =
        TrustClass::from_label(trust_text).ok_or_else(|| rule("extension_registry_trust"))?;
    let mut seen_dependencies = BTreeSet::new();
    for dependency in &dependencies {
        if !is_extension_id(&dependency.id) || dependency.id == extension_id {
            return Err(rule("extension_registry_dependency"));
        }
        match SemVer::parse(&dependency.version) {
            Ok(parsed) if parsed.to_string() == dependency.version => {}
            _ => return Err(rule("extension_registry_dependency")),
        }
        if !seen_dependencies.insert((dependency.id.as_str(), dependency.version.as_str())) {
            return Err(rule("extension_registry_dependency"));
        }
    }
    let mut seen_permissions = BTreeSet::new();
    for permission in &permissions {
        if !is_permission_target(&permission.target)
            || !seen_permissions.insert((permission.kind.as_str(), permission.target.as_str()))
        {
            return Err(rule("extension_registry_permission"));
        }
    }
    let mut seen_tools = BTreeSet::new();
    for tool in &tool_names {
        if !is_name_token(tool) || !seen_tools.insert(tool.as_str()) {
            return Err(rule("extension_registry_tool"));
        }
    }
    let mut seen_releases = BTreeSet::new();
    for release in &release_versions {
        match SemVer::parse(release) {
            Ok(parsed) if parsed.to_string() == *release => {}
            _ => return Err(rule("extension_registry_release")),
        }
        if !seen_releases.insert(release.clone()) {
            return Err(rule("extension_registry_release"));
        }
        if release == version {
            // the staged entry version must be one of its own releases
        }
    }
    if !seen_releases.contains(version) {
        return Err(rule("extension_registry_release"));
    }
    // Canonical ascending semantic order for release history.
    let mut parsed_releases: Vec<(SemVer, String)> = release_versions
        .into_iter()
        .map(|release| (SemVer::parse(&release).expect("validated"), release))
        .collect();
    parsed_releases.sort_by_key(|(version, _)| *version);
    let release_versions = parsed_releases
        .into_iter()
        .map(|(_, release)| release)
        .collect();
    if size_bytes_value > MAX_REGISTRY_SIZE_BYTES {
        return Err(rule("extension_registry_size_tokens"));
    }
    if context_overhead_value > MAX_CONTEXT_OVERHEAD_TOKENS {
        return Err(rule("extension_registry_size_tokens"));
    }
    if requires_account {
        return Err(rule("extension_registry_account_required"));
    }
    Ok(RegistryEntryDefinition {
        schema_version,
        registry_source: registry_source.to_string(),
        extension_id: extension_id.to_string(),
        version: version.to_string(),
        extension_type,
        name: name.to_string(),
        description: description.to_string(),
        author: author.to_string(),
        license: license.to_string(),
        trust_class,
        dependencies,
        permissions,
        tool_names: {
            let mut tools = tool_names;
            tools.sort();
            tools
        },
        release_versions,
        size_bytes: size_bytes_value,
        context_overhead_tokens: context_overhead_value,
        requires_account,
    })
}

/// Parses and validates a strict protocol or SDK descriptor.
pub fn parse_sdk_descriptor(json: &str) -> Result<SdkDescriptorDefinition, ExtensionError> {
    if json.len() > MAX_SDK_DESCRIPTOR_BYTES {
        return Err(rule("extension_sdk_size"));
    }
    let value: Value = serde_json::from_str(json).map_err(|_| rule("extension_sdk_parse"))?;
    let object = value
        .as_object()
        .ok_or_else(|| rule("extension_sdk_parse"))?;
    check_keys(
        object,
        &SDK_REQUIRED_KEYS,
        "extension_sdk_unknown_key",
        "extension_sdk_missing_key",
    )?;
    let capabilities_value = object
        .get("capabilities")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_sdk_field"))?;
    if capabilities_value.is_empty() || capabilities_value.len() > MAX_SDK_CAPABILITIES {
        return Err(rule("extension_sdk_capability"));
    }
    let schema_version = object
        .get("schema_version")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| rule("extension_sdk_field"))?;
    let sdk_text = required_str(object, "sdk", "extension_sdk_field")?;
    let protocol_version = required_str(object, "protocol_version", "extension_sdk_field")?;
    let package_name = required_str(object, "package_name", "extension_sdk_field")?;
    let python_core_required = object
        .get("python_core_required")
        .and_then(Value::as_bool)
        .ok_or_else(|| rule("extension_sdk_field"))?;
    let canonical_capabilities = capabilities_value
        .iter()
        .map(|item| item.as_str().map(str::to_string))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| rule("extension_sdk_field"))?;
    if schema_version != SDK_DESCRIPTOR_SCHEMA_VERSION {
        return Err(rule("extension_sdk_schema"));
    }
    let sdk = SdkKind::from_label(sdk_text).ok_or_else(|| rule("extension_sdk_sdk"))?;
    if !is_host_token(protocol_version, MAX_REGISTRY_TOKEN_CHARS) {
        return Err(rule("extension_sdk_protocol"));
    }
    let mut seen_capabilities = BTreeSet::new();
    for capability in &canonical_capabilities {
        if !SDK_CAPABILITY_ORDER.contains(&capability.as_str())
            || !seen_capabilities.insert(capability.as_str())
        {
            return Err(rule("extension_sdk_capability"));
        }
    }
    if !is_host_token(package_name, MAX_REGISTRY_TOKEN_CHARS) {
        return Err(rule("extension_sdk_package"));
    }
    if python_core_required {
        return Err(rule("extension_sdk_core_dependency"));
    }
    let capabilities = SDK_CAPABILITY_ORDER
        .iter()
        .filter(|candidate| seen_capabilities.contains(**candidate))
        .map(|candidate| candidate.to_string())
        .collect();
    Ok(SdkDescriptorDefinition {
        schema_version,
        sdk,
        protocol_version: protocol_version.to_string(),
        capabilities,
        package_name: package_name.to_string(),
        python_core_required,
    })
}

/// Validates developer-mode session list fields: synthetic credential names
/// only and mock provider identifiers only, both unique and bounded.
pub fn validate_dev_session_lists(
    synthetic_credentials: &[String],
    mock_providers: &[String],
) -> Result<(), ExtensionError> {
    if synthetic_credentials.len() > MAX_DEV_SYNTHETIC_CREDENTIALS {
        return Err(rule("extension_dev_limit"));
    }
    let mut seen_credentials = BTreeSet::new();
    for name in synthetic_credentials {
        if !is_name_token(name) || !seen_credentials.insert(name.as_str()) {
            return Err(rule("extension_dev_credential"));
        }
    }
    if mock_providers.len() > MAX_DEV_MOCK_PROVIDERS {
        return Err(rule("extension_dev_limit"));
    }
    let mut seen_providers = BTreeSet::new();
    for provider in mock_providers {
        if !is_host_token(provider, MAX_REGISTRY_TOKEN_CHARS)
            || !seen_providers.insert(provider.as_str())
        {
            return Err(rule("extension_dev_provider"));
        }
    }
    Ok(())
}

pub fn is_dev_session_id(value: &str) -> bool {
    is_host_token(value, MAX_DEV_SESSION_ID_CHARS)
}
