//! Strict extension manifest model and validation.
//!
//! A manifest is a JSON object with an exact key set (no optional keys; empty
//! arrays express "none"). Validation runs in a fixed order and stops at the
//! first violation with a fixed `extension_*` label:
//!
//! 1. size (`extension_manifest_size`), JSON syntax (`extension_manifest_parse`)
//! 2. exact key sets, top level first, then nested objects in document order
//!    (`extension_manifest_unknown_key`, `extension_manifest_missing_key`)
//! 3. typed decode with `deny_unknown_fields` (`extension_manifest_field`)
//! 4. semantic checks in the order: schema version, id, type, version, text
//!    fields, origin, compatibility, dependencies, entry points, tools,
//!    permissions, credentials, resource limits, config keys, persistence,
//!    activation filters.

use std::collections::BTreeSet;
use std::fmt;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{ExtensionError, SUPPORTED_EXTENSION_CONTRACT_VERSION, rule};

pub const MANIFEST_SCHEMA_VERSION: u32 = 1;
pub const MAX_MANIFEST_BYTES: usize = 16 * 1024;
pub const MAX_DEPENDENCIES: usize = 16;
pub const MAX_ENTRY_POINTS: usize = 16;
pub const MAX_TOOLS: usize = 32;
pub const MAX_PERMISSIONS: usize = 32;
pub const MAX_CREDENTIALS: usize = 16;
pub const MAX_CONFIG_KEYS: usize = 32;
pub const MAX_FILTER_VALUES: usize = 16;
pub const MAX_ID_CHARS: usize = 64;
pub const MAX_NAME_CHARS: usize = 80;
pub const MAX_DESCRIPTION_CHARS: usize = 512;
pub const MAX_LICENSE_CHARS: usize = 64;
pub const MAX_PERMISSION_TARGET_CHARS: usize = 256;
pub const MAX_PATH_CHARS: usize = 256;
pub const MAX_PATH_SEGMENT_CHARS: usize = 64;
const MAX_VERSION_PART: u32 = 999_999_999;

const TOP_LEVEL_KEYS: [&str; 18] = [
    "schema_version",
    "id",
    "type",
    "version",
    "name",
    "description",
    "license",
    "origin",
    "compatibility",
    "dependencies",
    "entry_points",
    "tools",
    "permissions",
    "credentials",
    "resource_limits",
    "config_keys",
    "persistence",
    "activation",
];
const COMPATIBILITY_KEYS: [&str; 2] = ["min_extension_contract", "platforms"];
const DEPENDENCY_KEYS: [&str; 2] = ["id", "version"];
const ENTRY_POINT_KEYS: [&str; 2] = ["kind", "path"];
const PERMISSION_KEYS: [&str; 2] = ["kind", "target"];
const RESOURCE_LIMIT_KEYS: [&str; 3] =
    ["max_context_tokens", "max_runtime_seconds", "max_memory_mb"];
const ACTIVATION_KEYS: [&str; 3] = ["languages", "phases", "roles"];

// ---------------------------------------------------------------------------
// Fixed vocabularies
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExtensionType {
    Skill,
    Tool,
    Plugin,
    McpServer,
    Hook,
    AgentTemplate,
    WorkflowTemplate,
    ProviderAdapter,
    ContextProcessor,
    OutputFilter,
    KnowledgeConnector,
    NotificationConnector,
    Evaluator,
    UiExtension,
    Theme,
}

pub const EXTENSION_TYPE_ORDER: [ExtensionType; 15] = [
    ExtensionType::Skill,
    ExtensionType::Tool,
    ExtensionType::Plugin,
    ExtensionType::McpServer,
    ExtensionType::Hook,
    ExtensionType::AgentTemplate,
    ExtensionType::WorkflowTemplate,
    ExtensionType::ProviderAdapter,
    ExtensionType::ContextProcessor,
    ExtensionType::OutputFilter,
    ExtensionType::KnowledgeConnector,
    ExtensionType::NotificationConnector,
    ExtensionType::Evaluator,
    ExtensionType::UiExtension,
    ExtensionType::Theme,
];

impl ExtensionType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Skill => "skill",
            Self::Tool => "tool",
            Self::Plugin => "plugin",
            Self::McpServer => "mcp_server",
            Self::Hook => "hook",
            Self::AgentTemplate => "agent_template",
            Self::WorkflowTemplate => "workflow_template",
            Self::ProviderAdapter => "provider_adapter",
            Self::ContextProcessor => "context_processor",
            Self::OutputFilter => "output_filter",
            Self::KnowledgeConnector => "knowledge_connector",
            Self::NotificationConnector => "notification_connector",
            Self::Evaluator => "evaluator",
            Self::UiExtension => "ui_extension",
            Self::Theme => "theme",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        EXTENSION_TYPE_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }

    /// Only the declarative `skill` type may be activated in the first slice;
    /// every other type is executable or reserved for later slices.
    pub fn is_activatable(self) -> bool {
        matches!(self, Self::Skill)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OriginKind {
    LocalDirectory,
    Archive,
    ProjectPackage,
    Manual,
}

pub const ORIGIN_KIND_ORDER: [OriginKind; 4] = [
    OriginKind::LocalDirectory,
    OriginKind::Archive,
    OriginKind::ProjectPackage,
    OriginKind::Manual,
];

impl OriginKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LocalDirectory => "local_directory",
            Self::Archive => "archive",
            Self::ProjectPackage => "project_package",
            Self::Manual => "manual",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        ORIGIN_KIND_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PermissionKind {
    FileRead,
    FileWrite,
    Network,
    Credential,
    Shell,
    Process,
    Mcp,
    Browser,
    Env,
}

pub const PERMISSION_KIND_ORDER: [PermissionKind; 9] = [
    PermissionKind::FileRead,
    PermissionKind::FileWrite,
    PermissionKind::Network,
    PermissionKind::Credential,
    PermissionKind::Shell,
    PermissionKind::Process,
    PermissionKind::Mcp,
    PermissionKind::Browser,
    PermissionKind::Env,
];

impl PermissionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FileRead => "file_read",
            Self::FileWrite => "file_write",
            Self::Network => "network",
            Self::Credential => "credential",
            Self::Shell => "shell",
            Self::Process => "process",
            Self::Mcp => "mcp",
            Self::Browser => "browser",
            Self::Env => "env",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        PERMISSION_KIND_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntryPointKind {
    Instructions,
    Script,
    Executable,
    Server,
    Module,
    Hook,
    Template,
    Workflow,
}

pub const ENTRY_POINT_KIND_ORDER: [EntryPointKind; 8] = [
    EntryPointKind::Instructions,
    EntryPointKind::Script,
    EntryPointKind::Executable,
    EntryPointKind::Server,
    EntryPointKind::Module,
    EntryPointKind::Hook,
    EntryPointKind::Template,
    EntryPointKind::Workflow,
];

impl EntryPointKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Instructions => "instructions",
            Self::Script => "script",
            Self::Executable => "executable",
            Self::Server => "server",
            Self::Module => "module",
            Self::Hook => "hook",
            Self::Template => "template",
            Self::Workflow => "workflow",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        ENTRY_POINT_KIND_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Platform {
    Any,
    Linux,
    Macos,
    Windows,
}

pub const PLATFORM_ORDER: [Platform; 4] = [
    Platform::Any,
    Platform::Linux,
    Platform::Macos,
    Platform::Windows,
];

impl Platform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Linux => "linux",
            Self::Macos => "macos",
            Self::Windows => "windows",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        PLATFORM_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Persistence {
    None,
    Project,
    Global,
}

pub const PERSISTENCE_ORDER: [Persistence; 3] =
    [Persistence::None, Persistence::Project, Persistence::Global];

impl Persistence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Project => "project",
            Self::Global => "global",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        PERSISTENCE_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

// ---------------------------------------------------------------------------
// Semantic version
// ---------------------------------------------------------------------------

/// `major.minor.patch` with decimal parts, no leading zeros, no pre-release
/// or build suffix (`+` is rejected).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl SemVer {
    pub fn parse(text: &str) -> Result<Self, ExtensionError> {
        let parts: Vec<&str> = text.split('.').collect();
        if parts.len() != 3 {
            return Err(rule("extension_version"));
        }
        let mut numbers = [0u32; 3];
        for (slot, part) in numbers.iter_mut().zip(parts) {
            if part.is_empty()
                || part.len() > 9
                || !part.bytes().all(|b| b.is_ascii_digit())
                || (part.len() > 1 && part.starts_with('0'))
            {
                return Err(rule("extension_version"));
            }
            let value: u32 = part.parse().map_err(|_| rule("extension_version"))?;
            if value > MAX_VERSION_PART {
                return Err(rule("extension_version"));
            }
            *slot = value;
        }
        Ok(Self {
            major: numbers[0],
            minor: numbers[1],
            patch: numbers[2],
        })
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

// ---------------------------------------------------------------------------
// Token and text helpers
// ---------------------------------------------------------------------------

/// Extension identity: `[a-z0-9][a-z0-9._-]{0,63}`.
pub fn is_extension_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_ID_CHARS
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes.iter().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

/// Tool, credential, config-key and filter names:
/// `[A-Za-z0-9_][A-Za-z0-9._:-]{0,63}`.
pub fn is_name_token(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_ID_CHARS
        && (bytes[0].is_ascii_alphanumeric() || bytes[0] == b'_')
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

/// Host-supplied identity tokens (project, actor, approval references):
/// ASCII alphanumerics plus `_ - . :`, bounded by `max_chars`.
pub fn is_host_token(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_chars
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

fn is_text(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && !value.chars().any(char::is_control)
        && value.trim() == value
}

fn is_license(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_LICENSE_CHARS
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
}

pub fn is_permission_target(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_PERMISSION_TARGET_CHARS
        && value.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'.' | b'_'
                        | b':'
                        | b'/'
                        | b'*'
                        | b'@'
                        | b'%'
                        | b'='
                        | b','
                        | b'+'
                        | b'~'
                        | b'-'
                )
        })
}

/// Normalized, relative, forward-slash package path: no empty, `.` or `..`
/// segments, no leading or trailing slash, no backslash, drive letters or
/// control characters.
pub fn validate_relative_path(path: &str, label: &'static str) -> Result<(), ExtensionError> {
    if path.is_empty() || path.len() > MAX_PATH_CHARS {
        return Err(rule(label));
    }
    for segment in path.split('/') {
        if segment.is_empty()
            || segment == "."
            || segment == ".."
            || segment.len() > MAX_PATH_SEGMENT_CHARS
            || !segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return Err(rule(label));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Typed manifest
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compatibility {
    pub min_extension_contract: u32,
    pub platforms: Vec<Platform>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    pub id: String,
    pub version: SemVer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryPoint {
    pub kind: EntryPointKind,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PermissionRequest {
    pub kind: PermissionKind,
    pub target: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceLimits {
    pub max_context_tokens: u32,
    pub max_runtime_seconds: u32,
    pub max_memory_mb: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ActivationFilters {
    pub languages: Vec<String>,
    pub phases: Vec<String>,
    pub roles: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub schema_version: u32,
    pub id: String,
    pub extension_type: ExtensionType,
    pub version: SemVer,
    pub name: String,
    pub description: String,
    pub license: String,
    pub origin: OriginKind,
    pub compatibility: Compatibility,
    pub dependencies: Vec<Dependency>,
    pub entry_points: Vec<EntryPoint>,
    pub tools: Vec<String>,
    pub permissions: Vec<PermissionRequest>,
    pub credentials: Vec<String>,
    pub resource_limits: ResourceLimits,
    pub config_keys: Vec<String>,
    pub persistence: Persistence,
    pub activation: ActivationFilters,
}

impl Manifest {
    /// Typed serialization. Its canonical form is the integrity-digest input.
    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("schema_version".into(), json!(self.schema_version));
        map.insert("id".into(), json!(self.id));
        map.insert("type".into(), json!(self.extension_type.as_str()));
        map.insert("version".into(), json!(self.version.to_string()));
        map.insert("name".into(), json!(self.name));
        map.insert("description".into(), json!(self.description));
        map.insert("license".into(), json!(self.license));
        map.insert("origin".into(), json!(self.origin.as_str()));
        map.insert(
            "compatibility".into(),
            json!({
                "min_extension_contract": self.compatibility.min_extension_contract,
                "platforms": self
                    .compatibility
                    .platforms
                    .iter()
                    .map(|platform| platform.as_str())
                    .collect::<Vec<_>>(),
            }),
        );
        map.insert(
            "dependencies".into(),
            Value::Array(
                self.dependencies
                    .iter()
                    .map(|dep| json!({"id": dep.id, "version": dep.version.to_string()}))
                    .collect(),
            ),
        );
        map.insert(
            "entry_points".into(),
            Value::Array(
                self.entry_points
                    .iter()
                    .map(|entry| json!({"kind": entry.kind.as_str(), "path": entry.path}))
                    .collect(),
            ),
        );
        map.insert("tools".into(), json!(self.tools));
        map.insert(
            "permissions".into(),
            Value::Array(
                self.permissions
                    .iter()
                    .map(|perm| json!({"kind": perm.kind.as_str(), "target": perm.target}))
                    .collect(),
            ),
        );
        map.insert("credentials".into(), json!(self.credentials));
        map.insert(
            "resource_limits".into(),
            json!({
                "max_context_tokens": self.resource_limits.max_context_tokens,
                "max_runtime_seconds": self.resource_limits.max_runtime_seconds,
                "max_memory_mb": self.resource_limits.max_memory_mb,
            }),
        );
        map.insert("config_keys".into(), json!(self.config_keys));
        map.insert("persistence".into(), json!(self.persistence.as_str()));
        map.insert(
            "activation".into(),
            json!({
                "languages": self.activation.languages,
                "phases": self.activation.phases,
                "roles": self.activation.roles,
            }),
        );
        Value::Object(map)
    }

    pub fn canonical_json(&self) -> String {
        canonical_json(&self.to_value())
    }
}

/// Deterministic JSON text: object keys sorted, no insignificant whitespace.
pub fn canonical_json(value: &Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).unwrap_or_default());
                out.push(':');
                if let Some(child) = map.get(key) {
                    write_canonical(child, out);
                }
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&serde_json::to_string(other).unwrap_or_default()),
    }
}

// ---------------------------------------------------------------------------
// Raw (decoded, not yet semantically validated) manifest
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCompatibility {
    min_extension_contract: u64,
    platforms: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDependency {
    id: String,
    version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntryPoint {
    kind: String,
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPermission {
    kind: String,
    target: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLimits {
    max_context_tokens: u64,
    max_runtime_seconds: u64,
    max_memory_mb: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawActivation {
    languages: Vec<String>,
    phases: Vec<String>,
    roles: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
    schema_version: u64,
    id: String,
    #[serde(rename = "type")]
    extension_type: String,
    version: String,
    name: String,
    description: String,
    license: String,
    origin: String,
    compatibility: RawCompatibility,
    dependencies: Vec<RawDependency>,
    entry_points: Vec<RawEntryPoint>,
    tools: Vec<String>,
    permissions: Vec<RawPermission>,
    credentials: Vec<String>,
    resource_limits: RawLimits,
    config_keys: Vec<String>,
    persistence: String,
    activation: RawActivation,
}

fn check_keys(value: &Value, expected: &[&str]) -> Result<(), ExtensionError> {
    let map = value
        .as_object()
        .ok_or_else(|| rule("extension_manifest_field"))?;
    if map.keys().any(|key| !expected.contains(&key.as_str())) {
        return Err(rule("extension_manifest_unknown_key"));
    }
    if expected.iter().any(|key| !map.contains_key(*key)) {
        return Err(rule("extension_manifest_missing_key"));
    }
    Ok(())
}

fn check_array_keys(
    map: &Map<String, Value>,
    key: &str,
    expected: &[&str],
) -> Result<(), ExtensionError> {
    // A non-array value is reported by the typed decode step.
    if let Some(Value::Array(items)) = map.get(key) {
        for item in items {
            if item.is_object() {
                check_keys(item, expected)?;
            }
        }
    }
    Ok(())
}

fn check_nested_object(
    map: &Map<String, Value>,
    key: &str,
    expected: &[&str],
) -> Result<(), ExtensionError> {
    if let Some(value) = map.get(key)
        && value.is_object()
    {
        check_keys(value, expected)?;
    }
    Ok(())
}

/// Parses and validates manifest JSON text.
pub fn parse_manifest(text: &str) -> Result<Manifest, ExtensionError> {
    if text.len() > MAX_MANIFEST_BYTES {
        return Err(rule("extension_manifest_size"));
    }
    let value: Value = serde_json::from_str(text).map_err(|_| rule("extension_manifest_parse"))?;
    parse_manifest_value(&value)
}

/// Validates an already decoded manifest value.
pub fn parse_manifest_value(value: &Value) -> Result<Manifest, ExtensionError> {
    let serialized_len = serde_json::to_string(value)
        .map_err(|_| rule("extension_manifest_parse"))?
        .len();
    if serialized_len > MAX_MANIFEST_BYTES {
        return Err(rule("extension_manifest_size"));
    }
    let map = value
        .as_object()
        .ok_or_else(|| rule("extension_manifest_parse"))?;
    check_keys(value, &TOP_LEVEL_KEYS)?;
    check_nested_object(map, "compatibility", &COMPATIBILITY_KEYS)?;
    check_array_keys(map, "dependencies", &DEPENDENCY_KEYS)?;
    check_array_keys(map, "entry_points", &ENTRY_POINT_KEYS)?;
    check_array_keys(map, "permissions", &PERMISSION_KEYS)?;
    check_nested_object(map, "resource_limits", &RESOURCE_LIMIT_KEYS)?;
    check_nested_object(map, "activation", &ACTIVATION_KEYS)?;
    let raw: RawManifest =
        serde_json::from_value(value.clone()).map_err(|_| rule("extension_manifest_field"))?;
    validate_raw(raw)
}

fn unique_names(values: &[String], max: usize, label: &'static str) -> Result<(), ExtensionError> {
    if values.len() > max {
        return Err(rule(label));
    }
    let mut seen = BTreeSet::new();
    for value in values {
        if !is_name_token(value) || !seen.insert(value.as_str()) {
            return Err(rule(label));
        }
    }
    Ok(())
}

fn validate_raw(raw: RawManifest) -> Result<Manifest, ExtensionError> {
    // 1. schema version
    if raw.schema_version != u64::from(MANIFEST_SCHEMA_VERSION) {
        return Err(rule("extension_schema_version"));
    }
    // 2. id
    if !is_extension_id(&raw.id) {
        return Err(rule("extension_id"));
    }
    // 3. type
    let extension_type =
        ExtensionType::from_label(&raw.extension_type).ok_or_else(|| rule("extension_type"))?;
    // 4. version
    let version = SemVer::parse(&raw.version)?;
    // 5. text fields
    if !is_text(&raw.name, MAX_NAME_CHARS)
        || !is_text(&raw.description, MAX_DESCRIPTION_CHARS)
        || !is_license(&raw.license)
    {
        return Err(rule("extension_text"));
    }
    // 6. origin
    let origin = OriginKind::from_label(&raw.origin).ok_or_else(|| rule("extension_origin"))?;
    // 7. compatibility
    let min_contract = u32::try_from(raw.compatibility.min_extension_contract)
        .map_err(|_| rule("extension_compatibility"))?;
    if min_contract == 0 || raw.compatibility.platforms.is_empty() {
        return Err(rule("extension_compatibility"));
    }
    let mut platforms = Vec::new();
    for label in &raw.compatibility.platforms {
        let platform =
            Platform::from_label(label).ok_or_else(|| rule("extension_compatibility"))?;
        if platforms.contains(&platform) {
            return Err(rule("extension_compatibility"));
        }
        platforms.push(platform);
    }
    if min_contract > SUPPORTED_EXTENSION_CONTRACT_VERSION {
        return Err(rule("extension_incompatible"));
    }
    // 8. dependencies (recorded only; resolution is a later slice)
    if raw.dependencies.len() > MAX_DEPENDENCIES {
        return Err(rule("extension_dependency"));
    }
    let mut dependencies = Vec::new();
    for dep in &raw.dependencies {
        if !is_extension_id(&dep.id)
            || dep.id == raw.id
            || dependencies
                .iter()
                .any(|seen: &Dependency| seen.id == dep.id)
        {
            return Err(rule("extension_dependency"));
        }
        dependencies.push(Dependency {
            id: dep.id.clone(),
            version: SemVer::parse(&dep.version).map_err(|_| rule("extension_dependency"))?,
        });
    }
    // 9. entry points
    if raw.entry_points.len() > MAX_ENTRY_POINTS {
        return Err(rule("extension_entry_point"));
    }
    let mut entry_points: Vec<EntryPoint> = Vec::new();
    for entry in &raw.entry_points {
        let kind =
            EntryPointKind::from_label(&entry.kind).ok_or_else(|| rule("extension_entry_point"))?;
        validate_relative_path(&entry.path, "extension_entry_point")?;
        if entry_points
            .iter()
            .any(|seen| seen.kind == kind && seen.path == entry.path)
        {
            return Err(rule("extension_entry_point"));
        }
        entry_points.push(EntryPoint {
            kind,
            path: entry.path.clone(),
        });
    }
    if extension_type == ExtensionType::Skill {
        let instructions: Vec<&EntryPoint> = entry_points
            .iter()
            .filter(|entry| entry.kind == EntryPointKind::Instructions)
            .collect();
        let only_declarative = entry_points.iter().all(|entry| {
            matches!(
                entry.kind,
                EntryPointKind::Instructions | EntryPointKind::Script
            )
        });
        if instructions.len() != 1 || instructions[0].path != "SKILL.md" || !only_declarative {
            return Err(rule("extension_entry_point"));
        }
    } else if matches!(
        extension_type,
        ExtensionType::Hook | ExtensionType::AgentTemplate | ExtensionType::WorkflowTemplate
    ) {
        let expected = match extension_type {
            ExtensionType::Hook => EntryPointKind::Hook,
            ExtensionType::AgentTemplate => EntryPointKind::Template,
            ExtensionType::WorkflowTemplate => EntryPointKind::Workflow,
            _ => unreachable!(),
        };
        let declared: Vec<&EntryPoint> = entry_points
            .iter()
            .filter(|entry| entry.kind == expected)
            .collect();
        let only_expected = entry_points.iter().all(|entry| {
            matches!(entry.kind, EntryPointKind::Instructions) || entry.kind == expected
        });
        let instructions: Vec<&EntryPoint> = entry_points
            .iter()
            .filter(|entry| entry.kind == EntryPointKind::Instructions)
            .collect();
        let instructions_ok =
            instructions.len() <= 1 && instructions.iter().all(|entry| entry.path == "SKILL.md");
        if declared.len() != 1 || !only_expected || !instructions_ok {
            return Err(rule("extension_entry_point"));
        }
    } else if entry_points.is_empty() {
        return Err(rule("extension_entry_point"));
    }
    // 10. tools
    unique_names(&raw.tools, MAX_TOOLS, "extension_tool")?;
    // 11. permissions
    if raw.permissions.len() > MAX_PERMISSIONS {
        return Err(rule("extension_permission_limit"));
    }
    let mut permissions: Vec<PermissionRequest> = Vec::new();
    for request in &raw.permissions {
        let kind = PermissionKind::from_label(&request.kind)
            .ok_or_else(|| rule("extension_permission_kind"))?;
        if !is_permission_target(&request.target) {
            return Err(rule("extension_permission_target"));
        }
        let candidate = PermissionRequest {
            kind,
            target: request.target.clone(),
        };
        if permissions.contains(&candidate) {
            return Err(rule("extension_permission_duplicate"));
        }
        permissions.push(candidate);
    }
    // 12. credentials (names only)
    unique_names(&raw.credentials, MAX_CREDENTIALS, "extension_credential")?;
    // 13. resource limits
    let limits = &raw.resource_limits;
    let max_context_tokens = u32::try_from(limits.max_context_tokens)
        .ok()
        .filter(|value| (1..=100_000).contains(value));
    let max_runtime_seconds = u32::try_from(limits.max_runtime_seconds)
        .ok()
        .filter(|value| *value <= 3_600);
    let max_memory_mb = u32::try_from(limits.max_memory_mb)
        .ok()
        .filter(|value| *value <= 8_192);
    let (Some(max_context_tokens), Some(max_runtime_seconds), Some(max_memory_mb)) =
        (max_context_tokens, max_runtime_seconds, max_memory_mb)
    else {
        return Err(rule("extension_resource_limit"));
    };
    // 14. config keys (names only, never values)
    unique_names(&raw.config_keys, MAX_CONFIG_KEYS, "extension_config_key")?;
    // 15. persistence
    let persistence =
        Persistence::from_label(&raw.persistence).ok_or_else(|| rule("extension_persistence"))?;
    // 16. activation filters
    unique_names(
        &raw.activation.languages,
        MAX_FILTER_VALUES,
        "extension_activation_filter",
    )?;
    unique_names(
        &raw.activation.phases,
        MAX_FILTER_VALUES,
        "extension_activation_filter",
    )?;
    unique_names(
        &raw.activation.roles,
        MAX_FILTER_VALUES,
        "extension_activation_filter",
    )?;

    Ok(Manifest {
        schema_version: MANIFEST_SCHEMA_VERSION,
        id: raw.id,
        extension_type,
        version,
        name: raw.name,
        description: raw.description,
        license: raw.license,
        origin,
        compatibility: Compatibility {
            min_extension_contract: min_contract,
            platforms,
        },
        dependencies,
        entry_points,
        tools: raw.tools,
        permissions,
        credentials: raw.credentials,
        resource_limits: ResourceLimits {
            max_context_tokens,
            max_runtime_seconds,
            max_memory_mb,
        },
        config_keys: raw.config_keys,
        persistence,
        activation: ActivationFilters {
            languages: raw.activation.languages,
            phases: raw.activation.phases,
            roles: raw.activation.roles,
        },
    })
}
