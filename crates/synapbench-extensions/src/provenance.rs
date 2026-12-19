//! Compatibility assessments, provenance/trust classes and advisories.
//!
//! Everything here is strict deterministic data validation: exact key sets,
//! typed decode, a fixed validation order with fixed `extension_*` labels and
//! no process, network or file-read surface. Compatibility assessments record
//! per-component labels for the seven target ecosystems; provenance records
//! source, revision, hashes, dependency provenance, license, signature signer
//! names and publisher tokens with trust-class invariants; advisories and
//! revocations are immutable records. Provenance never establishes safety or
//! grants activation, review, permission or availability.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use crate::manifest::{SemVer, is_extension_id, is_host_token, is_name_token};
use crate::{ExtensionError, rule};

pub const COMPATIBILITY_SCHEMA_VERSION: u32 = 1;
pub const MAX_COMPATIBILITY_ASSESSMENT_BYTES: usize = 8 * 1024;
pub const MAX_COMPATIBILITY_NOTE_CHARS: usize = 256;
pub const MAX_TARGET_VERSION_CHARS: usize = 64;
pub const MAX_EVIDENCE_REF_CHARS: usize = 128;

pub const PROVENANCE_SCHEMA_VERSION: u32 = 1;
pub const MAX_PROVENANCE_BYTES: usize = 16 * 1024;
pub const MAX_PROVENANCE_DEPENDENCIES: usize = 16;
pub const MAX_SIGNATURES: usize = 4;
pub const MAX_SIGNER_CHARS: usize = 64;
pub const MAX_PUBLISHER_CHARS: usize = 64;
pub const MAX_SOURCE_REF_CHARS: usize = 128;
pub const MAX_PROVENANCE_REVISION_CHARS: usize = 64;
pub const MAX_LICENSE_CHARS: usize = 64;

pub const ADVISORY_SCHEMA_VERSION: u32 = 1;
pub const MAX_ADVISORY_BYTES: usize = 4 * 1024;
pub const MAX_ADVISORY_ID_CHARS: usize = 64;
pub const MAX_ADVISORY_REASON_CHARS: usize = 64;
pub const MAX_ADVISORY_ISSUER_CHARS: usize = 64;

const COMPATIBILITY_REQUIRED_KEYS: [&str; 5] = [
    "schema_version",
    "target",
    "target_version",
    "components",
    "integrity_digest",
];
const COMPATIBILITY_OPTIONAL_KEYS: [&str; 1] = ["evidence_ref"];
const COMPATIBILITY_COMPONENT_KEYS: [&str; 5] = [
    "instructions",
    "skills",
    "commands",
    "hooks",
    "configuration",
];
const COMPATIBILITY_COMPONENT_FIELDS: [&str; 2] = ["label", "note"];

const PROVENANCE_REQUIRED_KEYS: [&str; 8] = [
    "schema_version",
    "trust_class",
    "source",
    "integrity_digest",
    "dependency_provenance",
    "license",
    "signatures",
    "local_edited",
];
const PROVENANCE_OPTIONAL_KEYS: [&str; 3] = ["revision", "base_digest", "publisher"];
const PROVENANCE_SOURCE_KEYS: [&str; 2] = ["kind", "reference"];
const PROVENANCE_DEPENDENCY_KEYS: [&str; 3] = ["id", "version", "integrity_digest"];

const ADVISORY_REQUIRED_KEYS: [&str; 8] = [
    "schema_version",
    "advisory_id",
    "kind",
    "extension_id",
    "version",
    "severity",
    "reason",
    "issuer",
];
const ADVISORY_OPTIONAL_KEYS: [&str; 1] = ["integrity_digest"];

// ---------------------------------------------------------------------------
// Compatibility vocabulary
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CompatibilityTarget {
    Hermes,
    ClaudeCode,
    Codex,
    Opencode,
    OpenClaw,
    AgentSkills,
    Mcp,
}

pub const COMPATIBILITY_TARGET_ORDER: [CompatibilityTarget; 7] = [
    CompatibilityTarget::Hermes,
    CompatibilityTarget::ClaudeCode,
    CompatibilityTarget::Codex,
    CompatibilityTarget::Opencode,
    CompatibilityTarget::OpenClaw,
    CompatibilityTarget::AgentSkills,
    CompatibilityTarget::Mcp,
];

impl CompatibilityTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hermes => "hermes",
            Self::ClaudeCode => "claude_code",
            Self::Codex => "codex",
            Self::Opencode => "opencode",
            Self::OpenClaw => "openclaw",
            Self::AgentSkills => "agent_skills",
            Self::Mcp => "mcp",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        COMPATIBILITY_TARGET_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

/// Compatibility labels from best to worst: the overall label is the worst
/// label among the five components.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CompatibilityLabel {
    FullyCompatible,
    Adapted,
    PartiallyCompatible,
    RequiresConfiguration,
    Unsupported,
    Blocked,
}

pub const COMPATIBILITY_LABEL_ORDER: [CompatibilityLabel; 6] = [
    CompatibilityLabel::FullyCompatible,
    CompatibilityLabel::Adapted,
    CompatibilityLabel::PartiallyCompatible,
    CompatibilityLabel::RequiresConfiguration,
    CompatibilityLabel::Unsupported,
    CompatibilityLabel::Blocked,
];

impl CompatibilityLabel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FullyCompatible => "fully_compatible",
            Self::Adapted => "adapted",
            Self::PartiallyCompatible => "partially_compatible",
            Self::RequiresConfiguration => "requires_configuration",
            Self::Unsupported => "unsupported",
            Self::Blocked => "blocked",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        COMPATIBILITY_LABEL_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatibilityComponent {
    pub label: CompatibilityLabel,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatibilityComponents {
    pub instructions: CompatibilityComponent,
    pub skills: CompatibilityComponent,
    pub commands: CompatibilityComponent,
    pub hooks: CompatibilityComponent,
    pub configuration: CompatibilityComponent,
}

impl CompatibilityComponents {
    pub fn labels(&self) -> [CompatibilityLabel; 5] {
        [
            self.instructions.label,
            self.skills.label,
            self.commands.label,
            self.hooks.label,
            self.configuration.label,
        ]
    }
}

/// Deterministic worst-label aggregation over the fixed label order.
pub fn aggregate_compatibility_label(labels: &[CompatibilityLabel]) -> CompatibilityLabel {
    labels
        .iter()
        .copied()
        .max()
        .unwrap_or(CompatibilityLabel::FullyCompatible)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatibilityAssessment {
    pub schema_version: u32,
    pub target: CompatibilityTarget,
    pub target_version: String,
    pub components: CompatibilityComponents,
    pub integrity_digest: String,
    pub evidence_ref: Option<String>,
}

impl CompatibilityAssessment {
    pub fn overall_label(&self) -> CompatibilityLabel {
        aggregate_compatibility_label(&self.components.labels())
    }
}

// ---------------------------------------------------------------------------
// Trust classes, sources and provenance
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TrustClass {
    BuiltIn,
    Verified,
    TrustedPublisher,
    Community,
    Local,
    Modified,
    Quarantined,
}

pub const TRUST_CLASS_ORDER: [TrustClass; 7] = [
    TrustClass::BuiltIn,
    TrustClass::Verified,
    TrustClass::TrustedPublisher,
    TrustClass::Community,
    TrustClass::Local,
    TrustClass::Modified,
    TrustClass::Quarantined,
];

impl TrustClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BuiltIn => "built_in",
            Self::Verified => "verified",
            Self::TrustedPublisher => "trusted_publisher",
            Self::Community => "community",
            Self::Local => "local",
            Self::Modified => "modified",
            Self::Quarantined => "quarantined",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        TRUST_CLASS_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

/// Effective trust class after matching visible revocations: a revocation
/// always forces `quarantined`, whatever provenance recorded.
pub fn effective_trust_class(
    recorded: Option<TrustClass>,
    revocation_matched: bool,
) -> Option<TrustClass> {
    if revocation_matched {
        Some(TrustClass::Quarantined)
    } else {
        recorded
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProvenanceSourceKind {
    LocalDirectory,
    Archive,
    ProjectPackage,
    Manual,
    GitRepository,
    Registry,
}

pub const PROVENANCE_SOURCE_KIND_ORDER: [ProvenanceSourceKind; 6] = [
    ProvenanceSourceKind::LocalDirectory,
    ProvenanceSourceKind::Archive,
    ProvenanceSourceKind::ProjectPackage,
    ProvenanceSourceKind::Manual,
    ProvenanceSourceKind::GitRepository,
    ProvenanceSourceKind::Registry,
];

impl ProvenanceSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LocalDirectory => "local_directory",
            Self::Archive => "archive",
            Self::ProjectPackage => "project_package",
            Self::Manual => "manual",
            Self::GitRepository => "git_repository",
            Self::Registry => "registry",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        PROVENANCE_SOURCE_KIND_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenanceSource {
    pub kind: ProvenanceSourceKind,
    pub reference: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenanceDependency {
    pub id: String,
    pub version: String,
    pub integrity_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenanceDefinition {
    pub schema_version: u32,
    pub trust_class: TrustClass,
    pub source: ProvenanceSource,
    pub revision: Option<String>,
    pub integrity_digest: String,
    pub base_digest: Option<String>,
    pub dependency_provenance: Vec<ProvenanceDependency>,
    pub license: String,
    pub signatures: Vec<String>,
    pub publisher: Option<String>,
    pub local_edited: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AdvisoryKind {
    Advisory,
    Revocation,
}

pub const ADVISORY_KIND_ORDER: [AdvisoryKind; 2] =
    [AdvisoryKind::Advisory, AdvisoryKind::Revocation];

impl AdvisoryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Advisory => "advisory",
            Self::Revocation => "revocation",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        ADVISORY_KIND_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AdvisorySeverity {
    Info,
    Low,
    Medium,
    High,
    Critical,
}

pub const ADVISORY_SEVERITY_ORDER: [AdvisorySeverity; 5] = [
    AdvisorySeverity::Info,
    AdvisorySeverity::Low,
    AdvisorySeverity::Medium,
    AdvisorySeverity::High,
    AdvisorySeverity::Critical,
];

impl AdvisorySeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        ADVISORY_SEVERITY_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdvisoryDefinition {
    pub schema_version: u32,
    pub advisory_id: String,
    pub kind: AdvisoryKind,
    pub extension_id: String,
    pub version: String,
    pub integrity_digest: Option<String>,
    pub severity: AdvisorySeverity,
    pub reason: String,
    pub issuer: String,
}

// ---------------------------------------------------------------------------
// Shared parsing helpers
// ---------------------------------------------------------------------------

fn check_keys(
    object: &Map<String, Value>,
    required: &[&str],
    optional: &[&str],
    unknown_label: &'static str,
    missing_label: &'static str,
) -> Result<(), ExtensionError> {
    for key in object.keys() {
        if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {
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

fn is_hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_bounded_note(value: &str, max_chars: usize) -> bool {
    value.chars().count() <= max_chars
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

fn required_str<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    label: &'static str,
) -> Result<&'a str, ExtensionError> {
    object[key].as_str().ok_or_else(|| rule(label))
}

fn optional_str<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    label: &'static str,
) -> Result<Option<&'a str>, ExtensionError> {
    match object.get(key) {
        None => Ok(None),
        Some(value) => value.as_str().map(Some).ok_or_else(|| rule(label)),
    }
}

fn parse_component(value: &Value) -> Result<CompatibilityComponent, ExtensionError> {
    let object = value
        .as_object()
        .ok_or_else(|| rule("extension_compatibility_field"))?;
    for key in object.keys() {
        if !COMPATIBILITY_COMPONENT_FIELDS.contains(&key.as_str()) {
            return Err(rule("extension_compatibility_component"));
        }
    }
    for key in COMPATIBILITY_COMPONENT_FIELDS {
        if !object.contains_key(key) {
            return Err(rule("extension_compatibility_component"));
        }
    }
    let label_text = required_str(object, "label", "extension_compatibility_field")?;
    let note = required_str(object, "note", "extension_compatibility_field")?;
    let label = CompatibilityLabel::from_label(label_text)
        .ok_or_else(|| rule("extension_compatibility_label"))?;
    if !is_bounded_note(note, MAX_COMPATIBILITY_NOTE_CHARS) {
        return Err(rule("extension_compatibility_field"));
    }
    Ok(CompatibilityComponent {
        label,
        note: note.to_string(),
    })
}

/// Parses and validates a strict compatibility assessment object.
pub fn parse_compatibility_assessment(
    json: &str,
) -> Result<CompatibilityAssessment, ExtensionError> {
    if json.len() > MAX_COMPATIBILITY_ASSESSMENT_BYTES {
        return Err(rule("extension_compatibility_size"));
    }
    let value: Value =
        serde_json::from_str(json).map_err(|_| rule("extension_compatibility_parse"))?;
    let object = value
        .as_object()
        .ok_or_else(|| rule("extension_compatibility_parse"))?;
    check_keys(
        object,
        &COMPATIBILITY_REQUIRED_KEYS,
        &COMPATIBILITY_OPTIONAL_KEYS,
        "extension_compatibility_unknown_key",
        "extension_compatibility_missing_key",
    )?;
    let components_object = object
        .get("components")
        .and_then(Value::as_object)
        .ok_or_else(|| rule("extension_compatibility_field"))?;
    for key in components_object.keys() {
        if !COMPATIBILITY_COMPONENT_KEYS.contains(&key.as_str()) {
            return Err(rule("extension_compatibility_component"));
        }
    }
    for key in COMPATIBILITY_COMPONENT_KEYS {
        if !components_object.contains_key(key) {
            return Err(rule("extension_compatibility_component"));
        }
    }
    let schema_version = object
        .get("schema_version")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| rule("extension_compatibility_field"))?;
    let target_text = required_str(object, "target", "extension_compatibility_field")?;
    let target_version_text =
        required_str(object, "target_version", "extension_compatibility_field")?;
    let integrity_digest_text =
        required_str(object, "integrity_digest", "extension_compatibility_field")?;
    let evidence_text = optional_str(object, "evidence_ref", "extension_compatibility_field")?;
    let components = CompatibilityComponents {
        instructions: parse_component(&components_object["instructions"])?,
        skills: parse_component(&components_object["skills"])?,
        commands: parse_component(&components_object["commands"])?,
        hooks: parse_component(&components_object["hooks"])?,
        configuration: parse_component(&components_object["configuration"])?,
    };
    if schema_version != COMPATIBILITY_SCHEMA_VERSION {
        return Err(rule("extension_compatibility_schema"));
    }
    let target = CompatibilityTarget::from_label(target_text)
        .ok_or_else(|| rule("extension_compatibility_target"))?;
    if !is_host_token(target_version_text, MAX_TARGET_VERSION_CHARS) {
        return Err(rule("extension_compatibility_target_version"));
    }
    if !is_hex_digest(integrity_digest_text) {
        return Err(rule("extension_compatibility_digest"));
    }
    if let Some(evidence) = evidence_text
        && !is_host_token(evidence, MAX_EVIDENCE_REF_CHARS)
    {
        return Err(rule("extension_compatibility_evidence"));
    }
    Ok(CompatibilityAssessment {
        schema_version,
        target,
        target_version: target_version_text.to_string(),
        components,
        integrity_digest: integrity_digest_text.to_string(),
        evidence_ref: evidence_text.map(str::to_string),
    })
}

/// Parses and validates a strict provenance object. When
/// `expected_integrity_digest` is given, the declared digest must equal it.
pub fn parse_provenance(
    json: &str,
    expected_integrity_digest: Option<&str>,
) -> Result<ProvenanceDefinition, ExtensionError> {
    if json.len() > MAX_PROVENANCE_BYTES {
        return Err(rule("extension_provenance_size"));
    }
    let value: Value =
        serde_json::from_str(json).map_err(|_| rule("extension_provenance_parse"))?;
    let object = value
        .as_object()
        .ok_or_else(|| rule("extension_provenance_parse"))?;
    check_keys(
        object,
        &PROVENANCE_REQUIRED_KEYS,
        &PROVENANCE_OPTIONAL_KEYS,
        "extension_provenance_unknown_key",
        "extension_provenance_missing_key",
    )?;
    let source_object = object
        .get("source")
        .and_then(Value::as_object)
        .ok_or_else(|| rule("extension_provenance_field"))?;
    check_keys(
        source_object,
        &PROVENANCE_SOURCE_KEYS,
        &[],
        "extension_provenance_unknown_key",
        "extension_provenance_missing_key",
    )?;
    let dependencies_value = object
        .get("dependency_provenance")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_provenance_field"))?;
    if dependencies_value.len() > MAX_PROVENANCE_DEPENDENCIES {
        return Err(rule("extension_provenance_dependency"));
    }
    for dependency in dependencies_value {
        let dependency_object = dependency
            .as_object()
            .ok_or_else(|| rule("extension_provenance_field"))?;
        check_keys(
            dependency_object,
            &PROVENANCE_DEPENDENCY_KEYS,
            &[],
            "extension_provenance_unknown_key",
            "extension_provenance_missing_key",
        )?;
    }
    let signatures_value = object
        .get("signatures")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_provenance_field"))?;
    if signatures_value.len() > MAX_SIGNATURES {
        return Err(rule("extension_provenance_signature"));
    }
    let signatures_typed = signatures_value
        .iter()
        .map(|item| item.as_str().map(str::to_string))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| rule("extension_provenance_field"))?;

    let schema_version = object
        .get("schema_version")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| rule("extension_provenance_field"))?;
    let trust_text = required_str(object, "trust_class", "extension_provenance_field")?;
    let source_kind_text = required_str(source_object, "kind", "extension_provenance_field")?;
    let source_reference = required_str(source_object, "reference", "extension_provenance_field")?;
    let revision_text = optional_str(object, "revision", "extension_provenance_field")?;
    let integrity_digest_text =
        required_str(object, "integrity_digest", "extension_provenance_field")?;
    let base_digest_text = optional_str(object, "base_digest", "extension_provenance_field")?;
    let license_text = required_str(object, "license", "extension_provenance_field")?;
    let publisher_text = optional_str(object, "publisher", "extension_provenance_field")?;
    let local_edited = object
        .get("local_edited")
        .and_then(Value::as_bool)
        .ok_or_else(|| rule("extension_provenance_field"))?;
    let mut dependencies = Vec::with_capacity(dependencies_value.len());
    for dependency in dependencies_value {
        let dependency_object = dependency
            .as_object()
            .ok_or_else(|| rule("extension_provenance_field"))?;
        let id = dependency_object["id"]
            .as_str()
            .ok_or_else(|| rule("extension_provenance_field"))?;
        let version = dependency_object["version"]
            .as_str()
            .ok_or_else(|| rule("extension_provenance_field"))?;
        let digest = dependency_object["integrity_digest"]
            .as_str()
            .ok_or_else(|| rule("extension_provenance_field"))?;
        if !is_extension_id(id) {
            return Err(rule("extension_provenance_dependency"));
        }
        match SemVer::parse(version) {
            Ok(parsed) if parsed.to_string() == version => {}
            _ => return Err(rule("extension_provenance_dependency")),
        }
        if !is_hex_digest(digest) {
            return Err(rule("extension_provenance_dependency"));
        }
        dependencies.push(ProvenanceDependency {
            id: id.to_string(),
            version: version.to_string(),
            integrity_digest: digest.to_string(),
        });
    }

    if schema_version != PROVENANCE_SCHEMA_VERSION {
        return Err(rule("extension_provenance_schema"));
    }
    let trust_class =
        TrustClass::from_label(trust_text).ok_or_else(|| rule("extension_provenance_trust"))?;
    let source_kind = ProvenanceSourceKind::from_label(source_kind_text)
        .ok_or_else(|| rule("extension_provenance_source"))?;
    if !is_host_token(source_reference, MAX_SOURCE_REF_CHARS) {
        return Err(rule("extension_provenance_source"));
    }
    if let Some(revision) = revision_text
        && !is_host_token(revision, MAX_PROVENANCE_REVISION_CHARS)
    {
        return Err(rule("extension_provenance_revision"));
    }
    if !is_hex_digest(integrity_digest_text) {
        return Err(rule("extension_provenance_digest"));
    }
    if let Some(expected) = expected_integrity_digest
        && expected != integrity_digest_text
    {
        return Err(rule("extension_provenance_digest"));
    }
    if let Some(base) = base_digest_text
        && !is_hex_digest(base)
    {
        return Err(rule("extension_provenance_base_digest"));
    }
    let mut seen_dependencies = BTreeSet::new();
    for dependency in &dependencies {
        if !seen_dependencies.insert((dependency.id.as_str(), dependency.version.as_str())) {
            return Err(rule("extension_provenance_dependency"));
        }
    }
    if !is_license(license_text) {
        return Err(rule("extension_provenance_license"));
    }
    let mut seen_signers = BTreeSet::new();
    for signature in &signatures_typed {
        if !is_host_token(signature, MAX_SIGNER_CHARS) || !seen_signers.insert(signature.as_str()) {
            return Err(rule("extension_provenance_signature"));
        }
    }
    if let Some(publisher) = publisher_text
        && !is_host_token(publisher, MAX_PUBLISHER_CHARS)
    {
        return Err(rule("extension_provenance_publisher"));
    }
    if trust_class != TrustClass::Modified
        && let Some(base) = base_digest_text
        && base != integrity_digest_text
    {
        return Err(rule("extension_provenance_trust"));
    }
    match trust_class {
        TrustClass::Verified => {
            if publisher_text.is_none() || signatures_typed.is_empty() {
                return Err(rule("extension_provenance_trust"));
            }
        }
        TrustClass::TrustedPublisher => {
            if publisher_text.is_none() {
                return Err(rule("extension_provenance_trust"));
            }
        }
        TrustClass::Modified => {
            let Some(base) = base_digest_text else {
                return Err(rule("extension_provenance_trust"));
            };
            if !local_edited || base == integrity_digest_text {
                return Err(rule("extension_provenance_trust"));
            }
        }
        _ => {}
    }
    Ok(ProvenanceDefinition {
        schema_version,
        trust_class,
        source: ProvenanceSource {
            kind: source_kind,
            reference: source_reference.to_string(),
        },
        revision: revision_text.map(str::to_string),
        integrity_digest: integrity_digest_text.to_string(),
        base_digest: base_digest_text.map(str::to_string),
        dependency_provenance: dependencies,
        license: license_text.to_string(),
        signatures: signatures_typed,
        publisher: publisher_text.map(str::to_string),
        local_edited,
    })
}

/// Parses and validates a strict advisory/revocation object.
pub fn parse_advisory(json: &str) -> Result<AdvisoryDefinition, ExtensionError> {
    if json.len() > MAX_ADVISORY_BYTES {
        return Err(rule("extension_advisory_size"));
    }
    let value: Value = serde_json::from_str(json).map_err(|_| rule("extension_advisory_parse"))?;
    let object = value
        .as_object()
        .ok_or_else(|| rule("extension_advisory_parse"))?;
    check_keys(
        object,
        &ADVISORY_REQUIRED_KEYS,
        &ADVISORY_OPTIONAL_KEYS,
        "extension_advisory_unknown_key",
        "extension_advisory_missing_key",
    )?;
    let schema_version = object
        .get("schema_version")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| rule("extension_advisory_field"))?;
    let advisory_id = required_str(object, "advisory_id", "extension_advisory_field")?;
    let kind_text = required_str(object, "kind", "extension_advisory_field")?;
    let extension_id = required_str(object, "extension_id", "extension_advisory_field")?;
    let version = required_str(object, "version", "extension_advisory_field")?;
    let digest_text = optional_str(object, "integrity_digest", "extension_advisory_field")?;
    let severity_text = required_str(object, "severity", "extension_advisory_field")?;
    let reason = required_str(object, "reason", "extension_advisory_field")?;
    let issuer = required_str(object, "issuer", "extension_advisory_field")?;
    if schema_version != ADVISORY_SCHEMA_VERSION {
        return Err(rule("extension_advisory_schema"));
    }
    if !is_host_token(advisory_id, MAX_ADVISORY_ID_CHARS) {
        return Err(rule("extension_advisory_id"));
    }
    let kind =
        AdvisoryKind::from_label(kind_text).ok_or_else(|| rule("extension_advisory_kind"))?;
    if !is_extension_id(extension_id) {
        return Err(rule("extension_advisory_extension"));
    }
    match SemVer::parse(version) {
        Ok(parsed) if parsed.to_string() == version => {}
        _ => return Err(rule("extension_advisory_version")),
    }
    if let Some(digest) = digest_text
        && !is_hex_digest(digest)
    {
        return Err(rule("extension_advisory_digest"));
    }
    let severity = AdvisorySeverity::from_label(severity_text)
        .ok_or_else(|| rule("extension_advisory_severity"))?;
    if !is_host_token(reason, MAX_ADVISORY_REASON_CHARS) {
        return Err(rule("extension_advisory_reason"));
    }
    if !is_host_token(issuer, MAX_ADVISORY_ISSUER_CHARS) {
        return Err(rule("extension_advisory_issuer"));
    }
    Ok(AdvisoryDefinition {
        schema_version,
        advisory_id: advisory_id.to_string(),
        kind,
        extension_id: extension_id.to_string(),
        version: version.to_string(),
        integrity_digest: digest_text.map(str::to_string),
        severity,
        reason: reason.to_string(),
        issuer: issuer.to_string(),
    })
}

// Keep the name-token helper referenced for future descriptors that use tool
// or signer names without widening the exported surface.
#[allow(dead_code)]
fn _name_token_is_used_by_registry(value: &str) -> bool {
    is_name_token(value)
}
