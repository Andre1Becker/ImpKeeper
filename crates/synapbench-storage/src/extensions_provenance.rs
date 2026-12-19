//! WP09 slice 5 storage: compatibility assessments, provenance/trust records,
//! advisories and revocations, staged offline registry entries, SDK
//! descriptors, developer-mode sessions/validations and the WP10 extension
//! telemetry boundary.
//!
//! Every call is an explicit trusted-host call, is schema-30 gated and is
//! keyed by the calling project or explicitly host-scoped. No call spawns a
//! process, opens a network connection, reads package files, registers an
//! account or calls a provider, model or package manager.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_extensions::{
    AdvisoryDefinition, AdvisoryKind, AdvisorySeverity, CompatibilityAssessment,
    CompatibilityTarget, ExtensionTelemetryDraft, ExtensionTelemetryStatus,
    ExtensionTelemetrySummary, InstallScope, PackageSnapshot, ProvenanceDefinition,
    ProvenanceSourceKind, RegistryEntryDefinition, SdkDescriptorDefinition, SdkKind, SemVer,
    TrustClass, canonical_json, effective_trust_class, estimate_tokens,
    extension_telemetry_status as pure_telemetry_status, is_dev_session_id, is_extension_id,
    is_host_token, parse_advisory, parse_compatibility_assessment, parse_provenance,
    parse_registry_entry, parse_sdk_descriptor, validate_dev_session_lists,
    validate_extension_telemetry_draft, validate_package,
};

use crate::db::Database;
use crate::error::StorageError;
use crate::extensions::{
    AuditEntry, ExtensionKey, ext_error, insert_audit, limit_ok, load_review, payload_error,
    pure_error, redact_unchanged, require_extension_schema, require_install, validate_actor,
    validate_key, validate_project, visible_installs,
};

const MAX_DEV_REASON_CHARS: usize = 64;
const MAX_DEV_EXPORT_VALIDATIONS: u32 = 256;

// ---------------------------------------------------------------------------
// Public request and record types
// ---------------------------------------------------------------------------

pub struct ExtensionCompatibilityRequest<'a> {
    pub project_id: &'a str,
    pub key: ExtensionKey<'a>,
    pub definition_json: &'a str,
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionCompatibilityRecord {
    pub assessment_seq: i64,
    pub project_id: String,
    pub install_seq: i64,
    pub install_scope: InstallScope,
    pub extension_id: String,
    pub version: String,
    pub integrity_digest: String,
    pub target: String,
    pub target_version: String,
    pub assessment: CompatibilityAssessment,
    pub overall_label: String,
    pub evidence_ref: String,
    pub assessed_by: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionCompatibilityOutcome {
    pub record: ExtensionCompatibilityRecord,
    pub unchanged: bool,
}

pub struct ExtensionProvenanceRequest<'a> {
    pub project_id: &'a str,
    pub key: ExtensionKey<'a>,
    pub definition_json: &'a str,
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionProvenanceRecord {
    pub provenance_seq: i64,
    pub project_id: String,
    pub install_seq: i64,
    pub install_scope: InstallScope,
    pub extension_id: String,
    pub version: String,
    pub integrity_digest: String,
    pub definition: ProvenanceDefinition,
    pub recorded_by: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionProvenanceOutcome {
    pub record: ExtensionProvenanceRecord,
    pub unchanged: bool,
}

pub enum ExtensionAdvisoryScope<'a> {
    Global,
    Project(&'a str),
}

pub struct ExtensionAdvisoryRequest<'a> {
    pub scope: ExtensionAdvisoryScope<'a>,
    pub definition_json: &'a str,
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionAdvisoryRecord {
    pub advisory_seq: i64,
    pub advisory_scope: String,
    pub project_id: String,
    pub definition: AdvisoryDefinition,
    pub recorded_by: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionAdvisoryOutcome {
    pub record: ExtensionAdvisoryRecord,
    pub unchanged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionTrustRecord {
    pub extension_id: String,
    pub version: String,
    pub integrity_digest: String,
    pub trust_class: Option<String>,
    pub effective_trust_class: Option<String>,
    pub revocation: bool,
    pub advisory_matches: u32,
}

pub struct ExtensionRegistryFilter<'a> {
    pub after_seq: i64,
    pub limit: u32,
    pub extension_id: Option<&'a str>,
    pub extension_type: Option<&'a str>,
    pub trust_class: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionRegistryRecord {
    pub registry_seq: i64,
    pub definition: RegistryEntryDefinition,
    pub advisory_matches: u32,
    pub revoked: bool,
    pub staged_by: String,
    pub staged_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionRegistryOutcome {
    pub record: ExtensionRegistryRecord,
    pub unchanged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionSdkRecord {
    pub sdk_seq: i64,
    pub definition: SdkDescriptorDefinition,
    pub staged_by: String,
    pub staged_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionSdkOutcome {
    pub record: ExtensionSdkRecord,
    pub unchanged: bool,
}

pub struct ExtensionDevSessionRequest<'a> {
    pub project_id: &'a str,
    pub session_id: &'a str,
    pub synthetic_credentials: &'a [String],
    pub mock_providers: &'a [String],
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionDevSessionRecord {
    pub session_seq: i64,
    pub project_id: String,
    pub session_id: String,
    pub status: String,
    pub synthetic_credentials: Vec<String>,
    pub mock_providers: Vec<String>,
    pub created_by: String,
    pub created_at: i64,
    pub stopped_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionDevSessionOutcome {
    pub record: ExtensionDevSessionRecord,
    pub unchanged: bool,
}

pub struct ExtensionDevValidationRequest<'a> {
    pub project_id: &'a str,
    pub session_id: &'a str,
    pub snapshot: &'a PackageSnapshot,
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionDevValidationRecord {
    pub validation_seq: i64,
    pub session_seq: i64,
    pub project_id: String,
    pub session_id: String,
    pub extension_id: String,
    pub version: String,
    pub snapshot_digest: String,
    pub outcome: String,
    pub reason: String,
    pub file_count: u32,
    pub permission_count: u32,
    pub estimated_context_tokens: u32,
    pub validated_by: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionDevValidationOutcome {
    pub record: ExtensionDevValidationRecord,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionTelemetryRecord {
    pub telemetry_seq: i64,
    pub project_id: String,
    pub task_id: Option<String>,
    pub kind: String,
    pub outcome: String,
    pub extension_id: Option<String>,
    pub version: Option<String>,
    pub item_count: u32,
    pub estimated_context_tokens: u32,
    pub label: String,
    pub created_at: i64,
}

pub struct ExtensionTelemetryPruneRequest<'a> {
    pub project_id: &'a str,
    pub before_unix_seconds: i64,
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionTelemetryPruneOutcome {
    pub project_id: String,
    pub removed: usize,
    pub pruned_at: i64,
}

// ---------------------------------------------------------------------------
// Validation helpers and row decoders
// ---------------------------------------------------------------------------

fn validate_version_text(version: &str) -> Result<(), StorageError> {
    match SemVer::parse(version) {
        Ok(parsed) if parsed.to_string() == version => Ok(()),
        _ => Err(ext_error("extension_identity")),
    }
}

fn is_hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn validate_session_id(session_id: &str) -> Result<(), StorageError> {
    if !is_dev_session_id(session_id) {
        return Err(ext_error("extension_dev_session"));
    }
    Ok(())
}

fn redact_definition(
    json_text: &str,
    redactor: &dyn PayloadRedactor,
) -> Result<String, StorageError> {
    let value: Value = serde_json::from_str(json_text).map_err(|_| payload_error())?;
    redact_unchanged(redactor, &value, "extension_redaction")?;
    Ok(canonical_json(&value))
}

const COMPATIBILITY_SELECT: &str = "SELECT assessment_seq, project_id, install_seq, install_scope,
    extension_id, version, integrity_digest, target, target_version, definition_json,
    overall_label, evidence_ref, assessed_by, created_at, updated_at,
    (SELECT extension_id FROM extension_installs i
      WHERE i.project_id = extension_compatibility_assessments.project_id
        AND i.install_seq = extension_compatibility_assessments.install_seq),
    (SELECT version FROM extension_installs i
      WHERE i.project_id = extension_compatibility_assessments.project_id
        AND i.install_seq = extension_compatibility_assessments.install_seq),
    (SELECT install_scope FROM extension_installs i
      WHERE i.project_id = extension_compatibility_assessments.project_id
        AND i.install_seq = extension_compatibility_assessments.install_seq)
    FROM extension_compatibility_assessments";

fn decode_compatibility_row(
    row: &rusqlite::Row<'_>,
) -> Result<ExtensionCompatibilityRecord, StorageError> {
    let scope_label: String = row.get(3)?;
    let extension_id: String = row.get(4)?;
    let version: String = row.get(5)?;
    let definition_json: String = row.get(9)?;
    let assessment =
        parse_compatibility_assessment(&definition_json).map_err(|_| payload_error())?;
    let target: String = row.get(7)?;
    let target_version: String = row.get(8)?;
    let integrity_digest: String = row.get(6)?;
    let overall_label: String = row.get(10)?;
    let evidence_ref: String = row.get(11)?;
    let install_extension_id: Option<String> = row.get(15)?;
    let install_version: Option<String> = row.get(16)?;
    let install_scope: Option<String> = row.get(17)?;
    if install_extension_id.as_deref() != Some(extension_id.as_str())
        || install_version.as_deref() != Some(version.as_str())
        || install_scope.as_deref() != Some(scope_label.as_str())
        || assessment.target.as_str() != target
        || assessment.target_version != target_version
        || assessment.integrity_digest != integrity_digest
        || assessment.evidence_ref.as_deref().unwrap_or("") != evidence_ref
        || assessment.overall_label().as_str() != overall_label
    {
        return Err(payload_error());
    }
    Ok(ExtensionCompatibilityRecord {
        assessment_seq: row.get(0)?,
        project_id: row.get(1)?,
        install_seq: row.get(2)?,
        install_scope: InstallScope::from_label(&scope_label).ok_or_else(payload_error)?,
        extension_id: row.get(4)?,
        version: row.get(5)?,
        integrity_digest,
        target,
        target_version,
        assessment,
        overall_label,
        evidence_ref,
        assessed_by: row.get(12)?,
        created_at: row.get(13)?,
        updated_at: row.get(14)?,
    })
}

const PROVENANCE_SELECT: &str = "SELECT provenance_seq, project_id, install_seq, install_scope,
    extension_id, version, integrity_digest, trust_class, source_kind, source_ref, revision,
    base_digest, dependency_provenance_json, license, signatures_json, publisher, local_edited,
    recorded_by, created_at, updated_at,
    (SELECT extension_id FROM extension_installs i
      WHERE i.project_id = extension_provenance.project_id
        AND i.install_seq = extension_provenance.install_seq),
    (SELECT version FROM extension_installs i
      WHERE i.project_id = extension_provenance.project_id
        AND i.install_seq = extension_provenance.install_seq),
    (SELECT install_scope FROM extension_installs i
      WHERE i.project_id = extension_provenance.project_id
        AND i.install_seq = extension_provenance.install_seq)
    FROM extension_provenance";

fn optional_column(value: String) -> Option<String> {
    if value.is_empty() { None } else { Some(value) }
}

fn decode_provenance_row(
    row: &rusqlite::Row<'_>,
) -> Result<ExtensionProvenanceRecord, StorageError> {
    let scope_label: String = row.get(3)?;
    let extension_id: String = row.get(4)?;
    let version: String = row.get(5)?;
    let definition_json = provenance_definition_json(row)?;
    let integrity_digest: String = row.get(6)?;
    let install_extension_id: Option<String> = row.get(20)?;
    let install_version: Option<String> = row.get(21)?;
    let install_scope: Option<String> = row.get(22)?;
    if install_extension_id.as_deref() != Some(extension_id.as_str())
        || install_version.as_deref() != Some(version.as_str())
        || install_scope.as_deref() != Some(scope_label.as_str())
    {
        return Err(payload_error());
    }
    let definition =
        parse_provenance(&definition_json, Some(&integrity_digest)).map_err(|_| payload_error())?;
    let trust_class: String = row.get(7)?;
    let source_kind: String = row.get(8)?;
    let source_ref: String = row.get(9)?;
    let revision: String = row.get(10)?;
    let base_digest: String = row.get(11)?;
    let license: String = row.get(13)?;
    let signatures: String = row.get(14)?;
    let publisher: String = row.get(15)?;
    let local_edited: i64 = row.get(16)?;
    if definition.trust_class.as_str() != trust_class
        || definition.source.kind.as_str() != source_kind
        || definition.source.reference != source_ref
        || definition.revision != optional_column(revision)
        || definition.base_digest != optional_column(base_digest)
        || definition.license != license
        || canonical_json(&json!(definition.signatures)) != signatures
        || definition.publisher != optional_column(publisher)
        || (local_edited != 0) != definition.local_edited
    {
        return Err(payload_error());
    }
    Ok(ExtensionProvenanceRecord {
        provenance_seq: row.get(0)?,
        project_id: row.get(1)?,
        install_seq: row.get(2)?,
        install_scope: InstallScope::from_label(&scope_label).ok_or_else(payload_error)?,
        extension_id: row.get(4)?,
        version: row.get(5)?,
        integrity_digest,
        definition,
        recorded_by: row.get(17)?,
        created_at: row.get(18)?,
        updated_at: row.get(19)?,
    })
}

fn provenance_definition_json(row: &rusqlite::Row<'_>) -> Result<String, StorageError> {
    let trust_class: String = row.get(7)?;
    let source_kind: String = row.get(8)?;
    let source_ref: String = row.get(9)?;
    let revision: String = row.get(10)?;
    let base_digest: String = row.get(11)?;
    let dependencies: String = row.get(12)?;
    let license: String = row.get(13)?;
    let signatures: String = row.get(14)?;
    let publisher: String = row.get(15)?;
    let local_edited: i64 = row.get(16)?;
    let mut value = json!({
        "schema_version": 1,
        "trust_class": trust_class,
        "source": { "kind": source_kind, "reference": source_ref },
        "integrity_digest": row.get::<_, String>(6)?,
        "dependency_provenance": serde_json::from_str::<Value>(&dependencies)
            .map_err(|_| payload_error())?,
        "license": license,
        "signatures": serde_json::from_str::<Value>(&signatures)
            .map_err(|_| payload_error())?,
        "local_edited": local_edited != 0,
    });
    if !revision.is_empty() {
        value["revision"] = json!(revision);
    }
    if !base_digest.is_empty() {
        value["base_digest"] = json!(base_digest);
    }
    if !publisher.is_empty() {
        value["publisher"] = json!(publisher);
    }
    Ok(value.to_string())
}

const ADVISORY_SELECT: &str = "SELECT advisory_seq, advisory_scope, project_id, advisory_id, kind,
    extension_id, version, integrity_digest, severity, reason, issuer, recorded_by, created_at
    FROM extension_advisories";

fn decode_advisory_row(row: &rusqlite::Row<'_>) -> Result<ExtensionAdvisoryRecord, StorageError> {
    let advisory_scope: String = row.get(1)?;
    let project_id: String = row.get(2)?;
    let advisory_id: String = row.get(3)?;
    let kind: String = row.get(4)?;
    let extension_id: String = row.get(5)?;
    let version: String = row.get(6)?;
    let integrity_digest: String = row.get(7)?;
    let severity: String = row.get(8)?;
    let reason: String = row.get(9)?;
    let issuer: String = row.get(10)?;
    match advisory_scope.as_str() {
        "global" if project_id.is_empty() => {}
        "project" if !project_id.is_empty() => {}
        _ => return Err(payload_error()),
    }
    let mut value = json!({
        "schema_version": 1,
        "advisory_id": advisory_id,
        "kind": kind,
        "extension_id": extension_id,
        "version": version,
        "severity": severity,
        "reason": reason,
        "issuer": issuer,
    });
    if !integrity_digest.is_empty() {
        value["integrity_digest"] = json!(integrity_digest);
    }
    let definition = parse_advisory(&value.to_string()).map_err(|_| payload_error())?;
    Ok(ExtensionAdvisoryRecord {
        advisory_seq: row.get(0)?,
        advisory_scope,
        project_id,
        definition,
        recorded_by: row.get(11)?,
        created_at: row.get(12)?,
    })
}

fn registry_definition_columns(
    definition: &RegistryEntryDefinition,
) -> (String, String, String, String) {
    let dependencies: Vec<Value> = definition
        .dependencies
        .iter()
        .map(|dependency| json!({ "id": dependency.id, "version": dependency.version }))
        .collect();
    let permissions: Vec<Value> = definition
        .permissions
        .iter()
        .map(|permission| json!({ "kind": permission.kind.as_str(), "target": permission.target }))
        .collect();
    let definition_json = json!({
        "schema_version": 1,
        "registry_source": definition.registry_source,
        "extension_id": definition.extension_id,
        "version": definition.version,
        "type": definition.extension_type.as_str(),
        "name": definition.name,
        "description": definition.description,
        "author": definition.author,
        "license": definition.license,
        "trust_class": definition.trust_class.as_str(),
        "dependencies": dependencies,
        "permissions": permissions,
        "tool_names": definition.tool_names,
        "release_versions": definition.release_versions,
        "size_bytes": definition.size_bytes,
        "context_overhead_tokens": definition.context_overhead_tokens,
        "requires_account": definition.requires_account,
    });
    (
        definition_json.to_string(),
        canonical_json(&json!(dependencies)),
        canonical_json(&json!(permissions)),
        canonical_json(&json!(definition.tool_names)),
    )
}

const REGISTRY_SELECT: &str = "SELECT registry_seq, registry_source, extension_id, version,
    extension_type, name, description, author, license, trust_class, dependencies_json,
    permissions_json, tool_names_json, release_versions_json, size_bytes,
    context_overhead_tokens, definition_json, staged_by, staged_at
    FROM extension_registry_entries";

fn decode_registry_row(row: &rusqlite::Row<'_>) -> Result<ExtensionRegistryRecord, StorageError> {
    let definition_json: String = row.get(16)?;
    let definition = parse_registry_entry(&definition_json).map_err(|_| payload_error())?;
    let registry_source: String = row.get(1)?;
    let extension_id: String = row.get(2)?;
    let version: String = row.get(3)?;
    let extension_type: String = row.get(4)?;
    let name: String = row.get(5)?;
    let description: String = row.get(6)?;
    let author: String = row.get(7)?;
    let license: String = row.get(8)?;
    let trust_class: String = row.get(9)?;
    let size_bytes: i64 = row.get(14)?;
    let context_overhead: i64 = row.get(15)?;
    let (_, dependencies_json, permissions_json, tool_names_json) =
        registry_definition_columns(&definition);
    let stored_dependencies: String = row.get(10)?;
    let stored_permissions: String = row.get(11)?;
    let stored_tools: String = row.get(12)?;
    let stored_releases: String = row.get(13)?;
    if definition.registry_source != registry_source
        || definition.extension_id != extension_id
        || definition.version != version
        || definition.extension_type.as_str() != extension_type
        || definition.name != name
        || definition.description != description
        || definition.author != author
        || definition.license != license
        || definition.trust_class.as_str() != trust_class
        || i64::from(definition.size_bytes) != size_bytes
        || i64::from(definition.context_overhead_tokens) != context_overhead
        || stored_releases != canonical_json(&json!(definition.release_versions))
    {
        return Err(payload_error());
    }
    let stored_dependency_values: Value =
        serde_json::from_str(&stored_dependencies).map_err(|_| payload_error())?;
    let dependency_values: Value =
        serde_json::from_str(&dependencies_json).map_err(|_| payload_error())?;
    if stored_dependency_values != dependency_values
        || stored_permissions != permissions_json
        || stored_tools != tool_names_json
    {
        return Err(payload_error());
    }
    Ok(ExtensionRegistryRecord {
        registry_seq: row.get(0)?,
        definition,
        advisory_matches: 0,
        revoked: false,
        staged_by: row.get(17)?,
        staged_at: row.get(18)?,
    })
}

const SDK_SELECT: &str = "SELECT sdk_seq, sdk, protocol_version, capabilities_json, package_name,
    definition_json, staged_by, staged_at FROM extension_sdk_descriptors";

fn decode_sdk_row(row: &rusqlite::Row<'_>) -> Result<ExtensionSdkRecord, StorageError> {
    let definition_json: String = row.get(5)?;
    let definition = parse_sdk_descriptor(&definition_json).map_err(|_| payload_error())?;
    let sdk: String = row.get(1)?;
    let protocol_version: String = row.get(2)?;
    let capabilities_json: String = row.get(3)?;
    let package_name: String = row.get(4)?;
    if definition.sdk.as_str() != sdk
        || definition.protocol_version != protocol_version
        || definition.package_name != package_name
        || capabilities_json != canonical_json(&json!(definition.capabilities))
    {
        return Err(payload_error());
    }
    Ok(ExtensionSdkRecord {
        sdk_seq: row.get(0)?,
        definition,
        staged_by: row.get(6)?,
        staged_at: row.get(7)?,
    })
}

const DEV_SESSION_SELECT: &str = "SELECT session_seq, project_id, session_id, status,
    synthetic_credentials_json, mock_providers_json, created_by, created_at, stopped_at
    FROM extension_dev_sessions";

fn decode_token_json(text: &str) -> Result<Vec<String>, StorageError> {
    let value: Value = serde_json::from_str(text).map_err(|_| payload_error())?;
    let items = value.as_array().ok_or_else(payload_error)?;
    items
        .iter()
        .map(|item| item.as_str().map(str::to_string).ok_or_else(payload_error))
        .collect()
}

fn decode_dev_session_row(
    row: &rusqlite::Row<'_>,
) -> Result<ExtensionDevSessionRecord, StorageError> {
    let project_id: String = row.get(1)?;
    let session_id: String = row.get(2)?;
    let status: String = row.get(3)?;
    if project_id.is_empty() || !is_dev_session_id(&session_id) {
        return Err(payload_error());
    }
    let credentials = decode_token_json(&row.get::<_, String>(4)?)?;
    let providers = decode_token_json(&row.get::<_, String>(5)?)?;
    validate_dev_session_lists(&credentials, &providers).map_err(|_| payload_error())?;
    let stopped_at: Option<i64> = row.get(8)?;
    match status.as_str() {
        "active" if stopped_at.is_none() => {}
        "stopped" if stopped_at.is_some() => {}
        _ => return Err(payload_error()),
    }
    Ok(ExtensionDevSessionRecord {
        session_seq: row.get(0)?,
        project_id,
        session_id,
        status,
        synthetic_credentials: credentials,
        mock_providers: providers,
        created_by: row.get(6)?,
        created_at: row.get(7)?,
        stopped_at,
    })
}

const DEV_VALIDATION_SELECT: &str = "SELECT validation_seq, session_seq, project_id, session_id,
    extension_id, version, snapshot_digest, outcome, reason, file_count, permission_count,
    estimated_context_tokens, validated_by, created_at,
    (SELECT project_id FROM extension_dev_sessions s
      WHERE s.session_seq = extension_dev_validations.session_seq),
    (SELECT session_id FROM extension_dev_sessions s
      WHERE s.session_seq = extension_dev_validations.session_seq)
    FROM extension_dev_validations";

fn decode_dev_validation_row(
    row: &rusqlite::Row<'_>,
) -> Result<ExtensionDevValidationRecord, StorageError> {
    let snapshot_digest: String = row.get(6)?;
    let outcome: String = row.get(7)?;
    let reason: String = row.get(8)?;
    let file_count: i64 = row.get(9)?;
    let permission_count: i64 = row.get(10)?;
    let estimated: i64 = row.get(11)?;
    let project_id: String = row.get(2)?;
    let session_id: String = row.get(3)?;
    let extension_id: String = row.get(4)?;
    let version: String = row.get(5)?;
    let session_project: Option<String> = row.get(14)?;
    let session_identity: Option<String> = row.get(15)?;
    if !(0..=256).contains(&file_count)
        || !(0..=32).contains(&permission_count)
        || !(0..=100_000).contains(&estimated)
        || project_id.is_empty()
        || !is_dev_session_id(&session_id)
        || !is_extension_id(&extension_id)
        || validate_version_text(&version).is_err()
        || !is_host_token(&reason, MAX_DEV_REASON_CHARS)
        || session_project.as_deref() != Some(project_id.as_str())
        || session_identity.as_deref() != Some(session_id.as_str())
    {
        return Err(payload_error());
    }
    match outcome.as_str() {
        "ok" if is_hex_digest(&snapshot_digest) && reason == "ok" => {}
        "failed"
            if reason != "ok"
                && reason != "extension_dev_permission_drift"
                && snapshot_digest.is_empty()
                && file_count == 0
                && permission_count == 0
                && estimated == 0 => {}
        "failed"
            if reason == "extension_dev_permission_drift" && is_hex_digest(&snapshot_digest) => {}
        _ => return Err(payload_error()),
    }
    Ok(ExtensionDevValidationRecord {
        validation_seq: row.get(0)?,
        session_seq: row.get(1)?,
        project_id,
        session_id,
        extension_id,
        version,
        snapshot_digest,
        outcome,
        reason,
        file_count: file_count as u32,
        permission_count: permission_count as u32,
        estimated_context_tokens: estimated as u32,
        validated_by: row.get(12)?,
        created_at: row.get(13)?,
    })
}

const TELEMETRY_SELECT: &str = "SELECT telemetry_seq, project_id, task_id, kind, outcome,
    extension_id, version, item_count, estimated_context_tokens, measurement_label,
    body_collected, external_requests_issued, created_at FROM extension_telemetry_events";

fn decode_telemetry_row(row: &rusqlite::Row<'_>) -> Result<ExtensionTelemetryRecord, StorageError> {
    let project_id: String = row.get(1)?;
    let task_id: String = row.get(2)?;
    let kind: String = row.get(3)?;
    let outcome: String = row.get(4)?;
    let extension_id: String = row.get(5)?;
    let version: String = row.get(6)?;
    let item_count: i64 = row.get(7)?;
    let estimated: i64 = row.get(8)?;
    let label: String = row.get(9)?;
    let body_collected: i64 = row.get(10)?;
    let external_requests: i64 = row.get(11)?;
    if body_collected != 0
        || external_requests != 0
        || !(0..=1_000_000).contains(&item_count)
        || !(0..=100_000).contains(&estimated)
    {
        return Err(ext_error("extension_telemetry_payload"));
    }
    let task_id = optional_column(task_id);
    let (extension_id, version) = match (extension_id.is_empty(), version.is_empty()) {
        (true, true) => (None, None),
        (false, false) => (Some(extension_id), Some(version)),
        _ => return Err(ext_error("extension_telemetry_payload")),
    };
    let draft = ExtensionTelemetryDraft {
        project_id: &project_id,
        task_id: task_id.as_deref(),
        kind: &kind,
        outcome: &outcome,
        extension_id: extension_id.as_deref(),
        version: version.as_deref(),
        item_count: item_count as u32,
        estimated_context_tokens: estimated as u32,
        label: &label,
        body_collected: false,
        external_requests_issued: 0,
    };
    validate_extension_telemetry_draft(&draft)
        .map_err(|_| ext_error("extension_telemetry_payload"))?;
    Ok(ExtensionTelemetryRecord {
        telemetry_seq: row.get(0)?,
        project_id,
        task_id,
        kind,
        outcome,
        extension_id,
        version,
        item_count: item_count as u32,
        estimated_context_tokens: estimated as u32,
        label,
        created_at: row.get(12)?,
    })
}

// ---------------------------------------------------------------------------
// Revocation helpers shared with activation, catalog, load, worker and MCP
// ---------------------------------------------------------------------------

/// True when any visible revocation (global or the project's own) matches the
/// extension id and exact version, either digest-agnostic or on the exact
/// installed integrity digest.
pub(crate) fn extension_revoked(
    conn: &Connection,
    project_id: &str,
    extension_id: &str,
    version: &str,
    integrity_digest: &str,
) -> Result<bool, StorageError> {
    let revoked: bool = conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM extension_advisories
            WHERE kind = 'revocation'
              AND extension_id = ?1 AND version = ?2
              AND (integrity_digest = '' OR integrity_digest = ?3)
              AND (advisory_scope = 'global'
                   OR (advisory_scope = 'project' AND project_id = ?4)))",
        params![extension_id, version, integrity_digest, project_id],
        |row| row.get(0),
    )?;
    Ok(revoked)
}

fn visible_advisory_records(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<ExtensionAdvisoryRecord>, StorageError> {
    let mut stmt = conn.prepare(&format!(
        "{ADVISORY_SELECT}
         WHERE advisory_scope = 'global'
            OR (advisory_scope = 'project' AND project_id = ?1)
         ORDER BY advisory_seq ASC"
    ))?;
    let rows = stmt
        .query_map(params![project_id], row_to_values)?
        .collect::<Result<Vec<_>, _>>()?;
    let mut records = Vec::with_capacity(rows.len());
    for values in rows {
        records.push(decode_advisory_values(values)?);
    }
    Ok(records)
}

fn row_to_values(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawAdvisoryRow> {
    Ok(RawAdvisoryRow {
        advisory_seq: row.get(0)?,
        advisory_scope: row.get(1)?,
        project_id: row.get(2)?,
        advisory_id: row.get(3)?,
        kind: row.get(4)?,
        extension_id: row.get(5)?,
        version: row.get(6)?,
        integrity_digest: row.get(7)?,
        severity: row.get(8)?,
        reason: row.get(9)?,
        issuer: row.get(10)?,
        recorded_by: row.get(11)?,
        created_at: row.get(12)?,
    })
}

struct RawAdvisoryRow {
    advisory_seq: i64,
    advisory_scope: String,
    project_id: String,
    advisory_id: String,
    kind: String,
    extension_id: String,
    version: String,
    integrity_digest: String,
    severity: String,
    reason: String,
    issuer: String,
    recorded_by: String,
    created_at: i64,
}

fn decode_advisory_values(raw: RawAdvisoryRow) -> Result<ExtensionAdvisoryRecord, StorageError> {
    match raw.advisory_scope.as_str() {
        "global" if raw.project_id.is_empty() => {}
        "project" if !raw.project_id.is_empty() => {}
        _ => return Err(payload_error()),
    }
    let mut value = json!({
        "schema_version": 1,
        "advisory_id": raw.advisory_id,
        "kind": raw.kind,
        "extension_id": raw.extension_id,
        "version": raw.version,
        "severity": raw.severity,
        "reason": raw.reason,
        "issuer": raw.issuer,
    });
    if !raw.integrity_digest.is_empty() {
        value["integrity_digest"] = json!(raw.integrity_digest);
    }
    let definition = parse_advisory(&value.to_string()).map_err(|_| payload_error())?;
    Ok(ExtensionAdvisoryRecord {
        advisory_seq: raw.advisory_seq,
        advisory_scope: raw.advisory_scope,
        project_id: raw.project_id,
        definition,
        recorded_by: raw.recorded_by,
        created_at: raw.created_at,
    })
}

fn registry_flags(
    conn: &Connection,
    extension_id: &str,
    version: &str,
) -> Result<(u32, bool), StorageError> {
    let advisory_matches: i64 = conn.query_row(
        "SELECT COUNT(*) FROM extension_advisories
         WHERE advisory_scope = 'global' AND kind = 'advisory'
           AND extension_id = ?1 AND version = ?2",
        params![extension_id, version],
        |row| row.get(0),
    )?;
    let revoked: bool = conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM extension_advisories
            WHERE advisory_scope = 'global' AND kind = 'revocation'
              AND extension_id = ?1 AND version = ?2)",
        params![extension_id, version],
        |row| row.get(0),
    )?;
    Ok((advisory_matches as u32, revoked))
}

// ---------------------------------------------------------------------------
// Database APIs
// ---------------------------------------------------------------------------

impl Database {
    /// Records or updates one project-scoped compatibility assessment bound to
    /// a project-visible install and its exact integrity digest.
    pub fn record_extension_compatibility_assessment(
        &mut self,
        request: &ExtensionCompatibilityRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionCompatibilityOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_key(&request.key)?;
        validate_actor(request.actor)?;
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "extension_id": request.key.extension_id,
                "version": request.key.version,
                "install_scope": request.key.scope.as_str(),
                "actor": request.actor,
            }),
            "extension_redaction",
        )?;
        let assessment =
            parse_compatibility_assessment(request.definition_json).map_err(pure_error)?;
        let canonical = redact_definition(request.definition_json, redactor)?;
        let now = clock.now_unix_seconds();
        let project_id = request.project_id;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let install = require_install(&tx, project_id, &request.key)?;
        if assessment.integrity_digest != install.record.integrity_digest {
            return Err(ext_error("extension_compatibility_digest"));
        }
        let target = assessment.target.as_str();
        let overall = assessment.overall_label().as_str();
        let evidence_ref = assessment.evidence_ref.clone().unwrap_or_default();
        let existing: Option<(i64, String)> = tx
            .query_row(
                "SELECT assessment_seq, definition_json FROM extension_compatibility_assessments
                 WHERE project_id = ?1 AND install_seq = ?2 AND target = ?3
                   AND target_version = ?4",
                params![
                    project_id,
                    install.install_seq,
                    target,
                    assessment.target_version
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((assessment_seq, stored)) = existing {
            if stored == canonical {
                let record = load_compatibility_by_seq(&tx, assessment_seq)?;
                tx.commit()?;
                return Ok(ExtensionCompatibilityOutcome {
                    record,
                    unchanged: true,
                });
            }
            tx.execute(
                "UPDATE extension_compatibility_assessments
                 SET integrity_digest = ?2, definition_json = ?3, overall_label = ?4,
                     evidence_ref = ?5, assessed_by = ?6, updated_at = ?7
                 WHERE assessment_seq = ?1",
                params![
                    assessment_seq,
                    install.record.integrity_digest,
                    canonical,
                    overall,
                    evidence_ref,
                    request.actor,
                    now,
                ],
            )?;
            insert_audit(
                &tx,
                &AuditEntry {
                    project_id,
                    install_scope: install.record.install_scope,
                    extension_id: &install.record.extension_id,
                    version: &install.record.version,
                    decision: "compatibility",
                    reason: "updated",
                    scope_kind: "project",
                    scope_id: project_id,
                    actor: request.actor,
                    now,
                },
            )?;
            let record = load_compatibility_by_seq(&tx, assessment_seq)?;
            tx.commit()?;
            return Ok(ExtensionCompatibilityOutcome {
                record,
                unchanged: false,
            });
        }
        tx.execute(
            "INSERT INTO extension_compatibility_assessments
                (project_id, install_seq, install_scope, extension_id, version,
                 integrity_digest, target, target_version, definition_json, overall_label,
                 evidence_ref, assessed_by, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
            params![
                project_id,
                install.install_seq,
                install.record.install_scope.as_str(),
                install.record.extension_id,
                install.record.version,
                install.record.integrity_digest,
                target,
                assessment.target_version,
                canonical,
                overall,
                evidence_ref,
                request.actor,
                now,
            ],
        )?;
        let assessment_seq = tx.last_insert_rowid();
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope: install.record.install_scope,
                extension_id: &install.record.extension_id,
                version: &install.record.version,
                decision: "compatibility",
                reason: "recorded",
                scope_kind: "project",
                scope_id: project_id,
                actor: request.actor,
                now,
            },
        )?;
        let record = load_compatibility_by_seq(&tx, assessment_seq)?;
        tx.commit()?;
        Ok(ExtensionCompatibilityOutcome {
            record,
            unchanged: false,
        })
    }

    pub fn get_extension_compatibility_assessment(
        &self,
        project_id: &str,
        key: &ExtensionKey<'_>,
        target: &str,
        target_version: &str,
    ) -> Result<ExtensionCompatibilityRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        validate_key(key)?;
        let target = CompatibilityTarget::from_label(target)
            .ok_or_else(|| ext_error("extension_compatibility_target"))?;
        if !is_host_token(target_version, 64) {
            return Err(ext_error("extension_compatibility_target_version"));
        }
        let install = require_install(&self.conn, project_id, key)?;
        let raw = self
            .conn
            .query_row(
                &format!(
                    "{COMPATIBILITY_SELECT}
                     WHERE project_id = ?1 AND install_seq = ?2 AND target = ?3
                       AND target_version = ?4"
                ),
                params![
                    project_id,
                    install.install_seq,
                    target.as_str(),
                    target_version
                ],
                |row| Ok(decode_compatibility_row(row)),
            )
            .optional()?;
        match raw {
            Some(record) => record,
            None => Err(ext_error("extension_compatibility_not_found")),
        }
    }

    pub fn list_extension_compatibility_assessments(
        &self,
        project_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<ExtensionCompatibilityRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        if after_seq < 0 {
            return Err(ext_error("extension_limit"));
        }
        limit_ok(limit)?;
        let mut stmt = self.conn.prepare(&format!(
            "{COMPATIBILITY_SELECT} WHERE project_id = ?1 AND assessment_seq > ?2
             ORDER BY assessment_seq ASC LIMIT ?3"
        ))?;
        let raw = stmt
            .query_map(params![project_id, after_seq, limit], |row| {
                Ok(decode_compatibility_row(row))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        raw.into_iter().collect()
    }

    /// Records or updates one provenance record for a project-visible install.
    pub fn record_extension_provenance(
        &mut self,
        request: &ExtensionProvenanceRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionProvenanceOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_key(&request.key)?;
        validate_actor(request.actor)?;
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "extension_id": request.key.extension_id,
                "version": request.key.version,
                "install_scope": request.key.scope.as_str(),
                "actor": request.actor,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let project_id = request.project_id;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let install = require_install(&tx, project_id, &request.key)?;
        let definition = parse_provenance(
            request.definition_json,
            Some(&install.record.integrity_digest),
        )
        .map_err(pure_error)?;
        let canonical = redact_definition(request.definition_json, redactor)?;
        let existing: Option<i64> = tx
            .query_row(
                "SELECT provenance_seq FROM extension_provenance
                 WHERE project_id = ?1 AND install_seq = ?2 AND integrity_digest = ?3",
                params![
                    project_id,
                    install.install_seq,
                    install.record.integrity_digest
                ],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(provenance_seq) = existing {
            let record = load_provenance_by_seq(&tx, provenance_seq)?;
            if provenance_canonical_json(&record.definition) == canonical {
                tx.commit()?;
                return Ok(ExtensionProvenanceOutcome {
                    record,
                    unchanged: true,
                });
            }
            tx.execute(
                "UPDATE extension_provenance
                 SET trust_class = ?2, source_kind = ?3, source_ref = ?4, revision = ?5,
                     base_digest = ?6, dependency_provenance_json = ?7, license = ?8,
                     signatures_json = ?9, publisher = ?10, local_edited = ?11,
                     recorded_by = ?12, updated_at = ?13
                 WHERE provenance_seq = ?1",
                params![
                    provenance_seq,
                    definition.trust_class.as_str(),
                    definition.source.kind.as_str(),
                    definition.source.reference,
                    definition.revision.as_deref().unwrap_or(""),
                    definition.base_digest.as_deref().unwrap_or(""),
                    provenance_dependencies_json(&definition),
                    definition.license,
                    canonical_json(&json!(definition.signatures)),
                    definition.publisher.as_deref().unwrap_or(""),
                    i64::from(definition.local_edited),
                    request.actor,
                    now,
                ],
            )?;
            insert_audit(
                &tx,
                &AuditEntry {
                    project_id,
                    install_scope: install.record.install_scope,
                    extension_id: &install.record.extension_id,
                    version: &install.record.version,
                    decision: "provenance",
                    reason: "updated",
                    scope_kind: "project",
                    scope_id: project_id,
                    actor: request.actor,
                    now,
                },
            )?;
            let record = load_provenance_by_seq(&tx, provenance_seq)?;
            tx.commit()?;
            return Ok(ExtensionProvenanceOutcome {
                record,
                unchanged: false,
            });
        }
        tx.execute(
            "INSERT INTO extension_provenance
                (project_id, install_seq, install_scope, extension_id, version,
                 integrity_digest, trust_class, source_kind, source_ref, revision,
                 base_digest, dependency_provenance_json, license, signatures_json,
                 publisher, local_edited, recorded_by, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                     ?17, ?18, ?18)",
            params![
                project_id,
                install.install_seq,
                install.record.install_scope.as_str(),
                install.record.extension_id,
                install.record.version,
                install.record.integrity_digest,
                definition.trust_class.as_str(),
                definition.source.kind.as_str(),
                definition.source.reference,
                definition.revision.as_deref().unwrap_or(""),
                definition.base_digest.as_deref().unwrap_or(""),
                provenance_dependencies_json(&definition),
                definition.license,
                canonical_json(&json!(definition.signatures)),
                definition.publisher.as_deref().unwrap_or(""),
                i64::from(definition.local_edited),
                request.actor,
                now,
            ],
        )?;
        let provenance_seq = tx.last_insert_rowid();
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope: install.record.install_scope,
                extension_id: &install.record.extension_id,
                version: &install.record.version,
                decision: "provenance",
                reason: "recorded",
                scope_kind: "project",
                scope_id: project_id,
                actor: request.actor,
                now,
            },
        )?;
        let record = load_provenance_by_seq(&tx, provenance_seq)?;
        tx.commit()?;
        Ok(ExtensionProvenanceOutcome {
            record,
            unchanged: false,
        })
    }

    pub fn get_extension_provenance(
        &self,
        project_id: &str,
        key: &ExtensionKey<'_>,
    ) -> Result<ExtensionProvenanceRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        validate_key(key)?;
        let install = require_install(&self.conn, project_id, key)?;
        let raw = self
            .conn
            .query_row(
                &format!(
                    "{PROVENANCE_SELECT}
                     WHERE project_id = ?1 AND install_seq = ?2 AND integrity_digest = ?3"
                ),
                params![
                    project_id,
                    install.install_seq,
                    install.record.integrity_digest
                ],
                |row| Ok(decode_provenance_row(row)),
            )
            .optional()?;
        match raw {
            Some(record) => record,
            None => Err(ext_error("extension_provenance_not_found")),
        }
    }

    pub fn list_extension_provenance(
        &self,
        project_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<ExtensionProvenanceRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        if after_seq < 0 {
            return Err(ext_error("extension_limit"));
        }
        limit_ok(limit)?;
        let mut stmt = self.conn.prepare(&format!(
            "{PROVENANCE_SELECT} WHERE project_id = ?1 AND provenance_seq > ?2
             ORDER BY provenance_seq ASC LIMIT ?3"
        ))?;
        let raw = stmt
            .query_map(params![project_id, after_seq, limit], |row| {
                Ok(decode_provenance_row(row))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        raw.into_iter().collect()
    }

    /// Records a global or project-scoped advisory or revocation. Existing
    /// rows are immutable: an exact duplicate is an idempotent no-op and a
    /// changed definition of the same advisory id conflicts.
    pub fn record_extension_advisory(
        &mut self,
        request: &ExtensionAdvisoryRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionAdvisoryOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        let (scope_label, project_id) = match &request.scope {
            ExtensionAdvisoryScope::Global => ("global", ""),
            ExtensionAdvisoryScope::Project(project_id) => {
                validate_project(project_id)?;
                ("project", *project_id)
            }
        };
        validate_actor(request.actor)?;
        redact_unchanged(
            redactor,
            &json!({
                "advisory_scope": scope_label,
                "project_id": project_id,
                "actor": request.actor,
            }),
            "extension_redaction",
        )?;
        let definition = parse_advisory(request.definition_json).map_err(pure_error)?;
        let canonical = redact_definition(request.definition_json, redactor)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<i64> = tx
            .query_row(
                "SELECT advisory_seq FROM extension_advisories
                 WHERE advisory_scope = ?1 AND project_id = ?2 AND advisory_id = ?3",
                params![scope_label, project_id, definition.advisory_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(advisory_seq) = existing {
            let record = load_advisory_by_seq(&tx, advisory_seq)?;
            let stored = advisory_definition_json(&record.definition);
            if stored == canonical {
                tx.commit()?;
                return Ok(ExtensionAdvisoryOutcome {
                    record,
                    unchanged: true,
                });
            }
            return Err(ext_error("extension_advisory_conflict"));
        }
        tx.execute(
            "INSERT INTO extension_advisories
                (advisory_scope, project_id, advisory_id, kind, extension_id, version,
                 integrity_digest, severity, reason, issuer, recorded_by, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                scope_label,
                project_id,
                definition.advisory_id,
                definition.kind.as_str(),
                definition.extension_id,
                definition.version,
                definition.integrity_digest.as_deref().unwrap_or(""),
                definition.severity.as_str(),
                definition.reason,
                definition.issuer,
                request.actor,
                now,
            ],
        )?;
        let advisory_seq = tx.last_insert_rowid();
        let install_scope = if scope_label == "global" {
            InstallScope::Global
        } else {
            InstallScope::Project
        };
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope,
                extension_id: &definition.extension_id,
                version: &definition.version,
                decision: "advisory",
                reason: "recorded",
                scope_kind: if scope_label == "global" {
                    "host"
                } else {
                    "project"
                },
                scope_id: project_id,
                actor: request.actor,
                now,
            },
        )?;
        let record = load_advisory_by_seq(&tx, advisory_seq)?;
        tx.commit()?;
        Ok(ExtensionAdvisoryOutcome {
            record,
            unchanged: false,
        })
    }

    pub fn list_extension_advisories(
        &self,
        project_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<ExtensionAdvisoryRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        if after_seq < 0 {
            return Err(ext_error("extension_limit"));
        }
        limit_ok(limit)?;
        let mut stmt = self.conn.prepare(&format!(
            "{ADVISORY_SELECT}
             WHERE (advisory_scope = 'global'
                    OR (advisory_scope = 'project' AND project_id = ?1))
               AND advisory_seq > ?2
             ORDER BY advisory_seq ASC LIMIT ?3"
        ))?;
        let raw = stmt
            .query_map(params![project_id, after_seq, limit], |row| {
                Ok(decode_advisory_row(row))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        raw.into_iter().collect()
    }

    /// Resolves recorded provenance, visible advisory matches and the
    /// effective trust class for a project-visible install. A matching
    /// revocation always forces `quarantined`; provenance alone grants nothing.
    pub fn resolve_extension_trust(
        &self,
        project_id: &str,
        key: &ExtensionKey<'_>,
    ) -> Result<ExtensionTrustRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        validate_key(key)?;
        let install = require_install(&self.conn, project_id, key)?;
        let recorded_seq: Option<i64> = self
            .conn
            .query_row(
                "SELECT provenance_seq FROM extension_provenance
                 WHERE project_id = ?1 AND install_seq = ?2 AND integrity_digest = ?3",
                params![
                    project_id,
                    install.install_seq,
                    install.record.integrity_digest
                ],
                |row| row.get(0),
            )
            .optional()?;
        let recorded_class = match recorded_seq {
            Some(recorded_seq) => Some(
                load_provenance_by_seq(&self.conn, recorded_seq)?
                    .definition
                    .trust_class,
            ),
            None => None,
        };
        let advisories = visible_advisory_records(&self.conn, project_id)?;
        let mut revocation = false;
        let mut advisory_matches: u32 = 0;
        for record in &advisories {
            let definition = &record.definition;
            if definition.extension_id != install.record.extension_id
                || definition.version != install.record.version
            {
                continue;
            }
            if let Some(digest) = &definition.integrity_digest
                && digest != &install.record.integrity_digest
            {
                continue;
            }
            match definition.kind {
                AdvisoryKind::Revocation => revocation = true,
                AdvisoryKind::Advisory => advisory_matches += 1,
            }
        }
        let effective = effective_trust_class(recorded_class, revocation);
        Ok(ExtensionTrustRecord {
            extension_id: install.record.extension_id,
            version: install.record.version,
            integrity_digest: install.record.integrity_digest,
            trust_class: recorded_class.map(|class| class.as_str().to_string()),
            effective_trust_class: effective.map(|class| class.as_str().to_string()),
            revocation,
            advisory_matches,
        })
    }

    /// Stages one offline registry catalog entry (metadata only, no network or
    /// account access and no install, review, activation, cache or lockfile).
    pub fn stage_extension_registry_entry(
        &mut self,
        definition_json: &str,
        actor: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionRegistryOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_actor(actor)?;
        let definition = parse_registry_entry(definition_json).map_err(pure_error)?;
        let _ = redact_definition(definition_json, redactor)?;
        redact_unchanged(
            redactor,
            &json!({
                "registry_source": &definition.registry_source,
                "extension_id": &definition.extension_id,
                "version": &definition.version,
                "actor": actor,
            }),
            "extension_redaction",
        )?;
        let (definition_canonical, dependencies_json, permissions_json, tool_names_json) =
            registry_definition_columns(&definition);
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<(i64, String)> = tx
            .query_row(
                "SELECT registry_seq, definition_json FROM extension_registry_entries
                 WHERE registry_source = ?1 AND extension_id = ?2 AND version = ?3",
                params![
                    definition.registry_source,
                    definition.extension_id,
                    definition.version
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((registry_seq, stored)) = existing {
            if stored == definition_canonical {
                let mut record = load_registry_by_seq(&tx, registry_seq)?;
                let (advisory_matches, revoked) = registry_flags(
                    &tx,
                    &record.definition.extension_id,
                    &record.definition.version,
                )?;
                record.advisory_matches = advisory_matches;
                record.revoked = revoked;
                tx.commit()?;
                return Ok(ExtensionRegistryOutcome {
                    record,
                    unchanged: true,
                });
            }
            return Err(ext_error("extension_registry_conflict"));
        }
        tx.execute(
            "INSERT INTO extension_registry_entries
                (registry_source, extension_id, version, extension_type, name, description,
                 author, license, trust_class, dependencies_json, permissions_json,
                 tool_names_json, release_versions_json, size_bytes, context_overhead_tokens,
                 definition_json, staged_by, staged_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                     ?17, ?18)",
            params![
                definition.registry_source,
                definition.extension_id,
                definition.version,
                definition.extension_type.as_str(),
                definition.name,
                definition.description,
                definition.author,
                definition.license,
                definition.trust_class.as_str(),
                dependencies_json,
                permissions_json,
                tool_names_json,
                canonical_json(&json!(definition.release_versions)),
                i64::from(definition.size_bytes),
                i64::from(definition.context_overhead_tokens),
                definition_canonical,
                actor,
                now,
            ],
        )?;
        let registry_seq = tx.last_insert_rowid();
        insert_audit(
            &tx,
            &AuditEntry {
                project_id: "",
                install_scope: InstallScope::Global,
                extension_id: &definition.extension_id,
                version: &definition.version,
                decision: "registry",
                reason: "staged",
                scope_kind: "host",
                scope_id: "",
                actor,
                now,
            },
        )?;
        let mut record = load_registry_by_seq(&tx, registry_seq)?;
        let (advisory_matches, revoked) = registry_flags(
            &tx,
            &record.definition.extension_id,
            &record.definition.version,
        )?;
        record.advisory_matches = advisory_matches;
        record.revoked = revoked;
        tx.commit()?;
        Ok(ExtensionRegistryOutcome {
            record,
            unchanged: false,
        })
    }

    pub fn get_extension_registry_entry(
        &self,
        registry_source: &str,
        extension_id: &str,
        version: &str,
    ) -> Result<ExtensionRegistryRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        if !is_host_token(registry_source, 64) {
            return Err(ext_error("extension_registry_source"));
        }
        if !is_extension_id(extension_id) {
            return Err(ext_error("extension_registry_id"));
        }
        validate_version_text(version).map_err(|_| ext_error("extension_registry_version"))?;
        let raw = self
            .conn
            .query_row(
                &format!(
                    "{REGISTRY_SELECT}
                     WHERE registry_source = ?1 AND extension_id = ?2 AND version = ?3"
                ),
                params![registry_source, extension_id, version],
                |row| Ok(decode_registry_row(row)),
            )
            .optional()?;
        let mut record = match raw {
            Some(record) => record?,
            None => return Err(ext_error("extension_registry_not_found")),
        };
        let (advisory_matches, revoked) = registry_flags(
            &self.conn,
            &record.definition.extension_id,
            &record.definition.version,
        )?;
        record.advisory_matches = advisory_matches;
        record.revoked = revoked;
        Ok(record)
    }

    pub fn list_extension_registry_entries(
        &self,
        filter: &ExtensionRegistryFilter<'_>,
    ) -> Result<Vec<ExtensionRegistryRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        if filter.after_seq < 0 {
            return Err(ext_error("extension_limit"));
        }
        limit_ok(filter.limit)?;
        if let Some(extension_id) = filter.extension_id
            && !is_extension_id(extension_id)
        {
            return Err(ext_error("extension_registry_filter"));
        }
        if let Some(extension_type) = filter.extension_type
            && !matches!(
                extension_type,
                "skill"
                    | "tool"
                    | "plugin"
                    | "mcp_server"
                    | "hook"
                    | "agent_template"
                    | "workflow_template"
                    | "provider_adapter"
                    | "context_processor"
                    | "output_filter"
                    | "knowledge_connector"
                    | "notification_connector"
                    | "evaluator"
                    | "ui_extension"
                    | "theme"
            )
        {
            return Err(ext_error("extension_registry_filter"));
        }
        if let Some(trust_class) = filter.trust_class
            && TrustClass::from_label(trust_class).is_none()
        {
            return Err(ext_error("extension_registry_filter"));
        }
        let mut stmt = self.conn.prepare(&format!(
            "{REGISTRY_SELECT}
             WHERE registry_seq > ?1
               AND (?2 IS NULL OR extension_id = ?2)
               AND (?3 IS NULL OR extension_type = ?3)
               AND (?4 IS NULL OR trust_class = ?4)
             ORDER BY registry_seq ASC LIMIT ?5"
        ))?;
        let raw = stmt
            .query_map(
                params![
                    filter.after_seq,
                    filter.extension_id,
                    filter.extension_type,
                    filter.trust_class,
                    filter.limit,
                ],
                |row| Ok(decode_registry_row(row)),
            )?
            .collect::<Result<Vec<_>, _>>()?;
        let mut records = Vec::with_capacity(raw.len());
        for record in raw {
            let mut record = record?;
            let (advisory_matches, revoked) = registry_flags(
                &self.conn,
                &record.definition.extension_id,
                &record.definition.version,
            )?;
            record.advisory_matches = advisory_matches;
            record.revoked = revoked;
            records.push(record);
        }
        Ok(records)
    }

    /// Stages one offline protocol/SDK descriptor (metadata only, no code
    /// bodies, no package manager or language runtime).
    pub fn stage_extension_sdk_descriptor(
        &mut self,
        definition_json: &str,
        actor: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionSdkOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_actor(actor)?;
        let definition = parse_sdk_descriptor(definition_json).map_err(pure_error)?;
        let _ = redact_definition(definition_json, redactor)?;
        redact_unchanged(
            redactor,
            &json!({
                "sdk": definition.sdk.as_str(),
                "protocol_version": &definition.protocol_version,
                "package_name": &definition.package_name,
                "actor": actor,
            }),
            "extension_redaction",
        )?;
        let normalized = sdk_definition_json(&definition);
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<(i64, String)> = tx
            .query_row(
                "SELECT sdk_seq, definition_json FROM extension_sdk_descriptors
                 WHERE sdk = ?1 AND protocol_version = ?2",
                params![definition.sdk.as_str(), definition.protocol_version],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((sdk_seq, stored)) = existing {
            if stored == normalized {
                let record = load_sdk_by_seq(&tx, sdk_seq)?;
                tx.commit()?;
                return Ok(ExtensionSdkOutcome {
                    record,
                    unchanged: true,
                });
            }
            return Err(ext_error("extension_sdk_conflict"));
        }
        tx.execute(
            "INSERT INTO extension_sdk_descriptors
                (sdk, protocol_version, capabilities_json, package_name, definition_json,
                 staged_by, staged_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                definition.sdk.as_str(),
                definition.protocol_version,
                canonical_json(&json!(definition.capabilities)),
                definition.package_name,
                normalized,
                actor,
                now,
            ],
        )?;
        let sdk_seq = tx.last_insert_rowid();
        insert_audit(
            &tx,
            &AuditEntry {
                project_id: "",
                install_scope: InstallScope::Global,
                extension_id: definition.sdk.as_str(),
                version: &definition.protocol_version,
                decision: "sdk",
                reason: "staged",
                scope_kind: "host",
                scope_id: "",
                actor,
                now,
            },
        )?;
        let record = load_sdk_by_seq(&tx, sdk_seq)?;
        tx.commit()?;
        Ok(ExtensionSdkOutcome {
            record,
            unchanged: false,
        })
    }

    pub fn get_extension_sdk_descriptor(
        &self,
        sdk: &str,
        protocol_version: &str,
    ) -> Result<ExtensionSdkRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        let sdk = SdkKind::from_label(sdk).ok_or_else(|| ext_error("extension_sdk_sdk"))?;
        if !is_host_token(protocol_version, 64) {
            return Err(ext_error("extension_sdk_protocol"));
        }
        let raw = self
            .conn
            .query_row(
                &format!("{SDK_SELECT} WHERE sdk = ?1 AND protocol_version = ?2"),
                params![sdk.as_str(), protocol_version],
                |row| Ok(decode_sdk_row(row)),
            )
            .optional()?;
        match raw {
            Some(record) => record,
            None => Err(ext_error("extension_sdk_not_found")),
        }
    }

    pub fn list_extension_sdk_descriptors(
        &self,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<ExtensionSdkRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        if after_seq < 0 {
            return Err(ext_error("extension_limit"));
        }
        limit_ok(limit)?;
        let mut stmt = self.conn.prepare(&format!(
            "{SDK_SELECT} WHERE sdk_seq > ?1 ORDER BY sdk_seq ASC LIMIT ?2"
        ))?;
        let raw = stmt
            .query_map(params![after_seq, limit], |row| Ok(decode_sdk_row(row)))?
            .collect::<Result<Vec<_>, _>>()?;
        raw.into_iter().collect()
    }

    /// Starts an isolated developer-mode session with synthetic credential
    /// names and mock provider identifiers only.
    pub fn start_extension_dev_session(
        &mut self,
        request: &ExtensionDevSessionRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionDevSessionOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_actor(request.actor)?;
        validate_session_id(request.session_id)?;
        validate_dev_session_lists(request.synthetic_credentials, request.mock_providers)
            .map_err(pure_error)?;
        let mut credentials = request.synthetic_credentials.to_vec();
        credentials.sort();
        let mut providers = request.mock_providers.to_vec();
        providers.sort();
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "session_id": request.session_id,
                "actor": request.actor,
                "synthetic_credentials": credentials,
                "mock_providers": providers,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<i64> = tx
            .query_row(
                "SELECT session_seq FROM extension_dev_sessions
                 WHERE project_id = ?1 AND session_id = ?2",
                params![request.project_id, request.session_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(session_seq) = existing {
            let record = load_dev_session_by_seq(&tx, session_seq)?;
            if record.status == "active"
                && record.synthetic_credentials == credentials
                && record.mock_providers == providers
            {
                tx.commit()?;
                return Ok(ExtensionDevSessionOutcome {
                    record,
                    unchanged: true,
                });
            }
            return Err(ext_error("extension_dev_conflict"));
        }
        tx.execute(
            "INSERT INTO extension_dev_sessions
                (project_id, session_id, status, synthetic_credentials_json,
                 mock_providers_json, created_by, created_at, stopped_at)
             VALUES (?1, ?2, 'active', ?3, ?4, ?5, ?6, NULL)",
            params![
                request.project_id,
                request.session_id,
                canonical_json(&json!(credentials)),
                canonical_json(&json!(providers)),
                request.actor,
                now,
            ],
        )?;
        let session_seq = tx.last_insert_rowid();
        insert_audit(
            &tx,
            &AuditEntry {
                project_id: request.project_id,
                install_scope: InstallScope::Project,
                extension_id: "dev_session",
                version: request.session_id,
                decision: "dev_session",
                reason: "started",
                scope_kind: "project",
                scope_id: request.project_id,
                actor: request.actor,
                now,
            },
        )?;
        let record = load_dev_session_by_seq(&tx, session_seq)?;
        tx.commit()?;
        Ok(ExtensionDevSessionOutcome {
            record,
            unchanged: false,
        })
    }

    pub fn stop_extension_dev_session(
        &mut self,
        project_id: &str,
        session_id: &str,
        actor: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionDevSessionOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        validate_actor(actor)?;
        validate_session_id(session_id)?;
        redact_unchanged(
            redactor,
            &json!({
                "project_id": project_id,
                "session_id": session_id,
                "actor": actor,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let session_seq: i64 = tx
            .query_row(
                "SELECT session_seq FROM extension_dev_sessions
                 WHERE project_id = ?1 AND session_id = ?2",
                params![project_id, session_id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| ext_error("extension_dev_not_found"))?;
        let record = load_dev_session_by_seq(&tx, session_seq)?;
        if record.status == "stopped" {
            tx.commit()?;
            return Ok(ExtensionDevSessionOutcome {
                record,
                unchanged: true,
            });
        }
        tx.execute(
            "UPDATE extension_dev_sessions
             SET status = 'stopped', stopped_at = ?2
             WHERE session_seq = ?1",
            params![session_seq, now],
        )?;
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope: InstallScope::Project,
                extension_id: "dev_session",
                version: session_id,
                decision: "dev_session",
                reason: "stopped",
                scope_kind: "project",
                scope_id: project_id,
                actor,
                now,
            },
        )?;
        let record = load_dev_session_by_seq(&tx, session_seq)?;
        tx.commit()?;
        Ok(ExtensionDevSessionOutcome {
            record,
            unchanged: false,
        })
    }

    pub fn get_extension_dev_session(
        &self,
        project_id: &str,
        session_id: &str,
    ) -> Result<ExtensionDevSessionRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        validate_session_id(session_id)?;
        let raw = self
            .conn
            .query_row(
                &format!("{DEV_SESSION_SELECT} WHERE project_id = ?1 AND session_id = ?2"),
                params![project_id, session_id],
                |row| Ok(decode_dev_session_row(row)),
            )
            .optional()?;
        match raw {
            Some(record) => record,
            None => Err(ext_error("extension_dev_not_found")),
        }
    }

    pub fn list_extension_dev_sessions(
        &self,
        project_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<ExtensionDevSessionRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        if after_seq < 0 {
            return Err(ext_error("extension_limit"));
        }
        limit_ok(limit)?;
        let mut stmt = self.conn.prepare(&format!(
            "{DEV_SESSION_SELECT} WHERE project_id = ?1 AND session_seq > ?2
             ORDER BY session_seq ASC LIMIT ?3"
        ))?;
        let raw = stmt
            .query_map(params![project_id, after_seq, limit], |row| {
                Ok(decode_dev_session_row(row))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        raw.into_iter().collect()
    }

    /// Validates an in-memory snapshot in developer mode and records one
    /// append-only validation row without installing, reviewing, activating,
    /// granting or spawning anything.
    pub fn validate_extension_dev_snapshot(
        &mut self,
        request: &ExtensionDevValidationRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionDevValidationOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_actor(request.actor)?;
        validate_session_id(request.session_id)?;
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "session_id": request.session_id,
                "actor": request.actor,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let session_seq: i64 = tx
            .query_row(
                "SELECT session_seq FROM extension_dev_sessions
                 WHERE project_id = ?1 AND session_id = ?2",
                params![request.project_id, request.session_id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| ext_error("extension_dev_not_found"))?;
        let session = load_dev_session_by_seq(&tx, session_seq)?;
        if session.status != "active" {
            return Err(ext_error("extension_dev_session_stopped"));
        }
        let manifest = &request.snapshot.manifest;
        let extension_id = manifest.id.clone();
        let version = manifest.version.to_string();
        let (snapshot_digest, outcome, reason, file_count, permission_count, estimated) =
            match validate_package(request.snapshot) {
                Err(error) => (
                    String::new(),
                    "failed",
                    error.label().to_string(),
                    0u32,
                    0u32,
                    0u32,
                ),
                Ok(validated) => {
                    let file_count = request.snapshot.files.len() as u32;
                    let permission_count = validated.snapshot.manifest.permissions.len() as u32;
                    let estimated = estimate_tokens(request.snapshot.skill_md.len()).min(100_000);
                    let mut outcome = "ok";
                    let mut reason = "ok";
                    let installs = visible_installs(&tx, request.project_id)?;
                    for install in &installs {
                        if install.record.extension_id != manifest.id
                            || install.record.version != version
                        {
                            continue;
                        }
                        if let Some(review) = load_review(&tx, request.project_id, install)?
                            && review.permission_digest != validated.permission_digest
                        {
                            outcome = "failed";
                            reason = "extension_dev_permission_drift";
                        }
                    }
                    (
                        validated.integrity_digest,
                        outcome,
                        reason.to_string(),
                        file_count,
                        permission_count,
                        estimated,
                    )
                }
            };
        tx.execute(
            "INSERT INTO extension_dev_validations
                (session_seq, project_id, session_id, extension_id, version, snapshot_digest,
                 outcome, reason, file_count, permission_count, estimated_context_tokens,
                 validated_by, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                session_seq,
                request.project_id,
                request.session_id,
                extension_id,
                version,
                snapshot_digest,
                outcome,
                reason,
                i64::from(file_count),
                i64::from(permission_count),
                i64::from(estimated),
                request.actor,
                now,
            ],
        )?;
        let validation_seq = tx.last_insert_rowid();
        insert_audit(
            &tx,
            &AuditEntry {
                project_id: request.project_id,
                install_scope: InstallScope::Project,
                extension_id: &extension_id,
                version: &version,
                decision: "dev_validate",
                reason: outcome,
                scope_kind: "project",
                scope_id: request.project_id,
                actor: request.actor,
                now,
            },
        )?;
        let record = load_dev_validation_by_seq(&tx, validation_seq)?;
        tx.commit()?;
        Ok(ExtensionDevValidationOutcome { record })
    }

    /// Returns a bounded redacted export of one developer-mode session and its
    /// validation history; no snapshot body, secret or credential value exists
    /// in the export.
    pub fn export_extension_dev_session(
        &self,
        project_id: &str,
        session_id: &str,
        redactor: &dyn PayloadRedactor,
    ) -> Result<String, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        validate_session_id(session_id)?;
        let session = self.get_extension_dev_session(project_id, session_id)?;
        let mut stmt = self.conn.prepare(&format!(
            "{DEV_VALIDATION_SELECT} WHERE project_id = ?1 AND session_id = ?2
             ORDER BY validation_seq ASC LIMIT ?3"
        ))?;
        let raw = stmt
            .query_map(
                params![project_id, session_id, MAX_DEV_EXPORT_VALIDATIONS],
                |row| Ok(decode_dev_validation_row(row)),
            )?
            .collect::<Result<Vec<_>, _>>()?;
        let validations = raw.into_iter().collect::<Result<Vec<_>, _>>()?;
        let payload = json!({
            "session": {
                "session_id": session.session_id,
                "project_id": session.project_id,
                "status": session.status,
                "synthetic_credentials": session.synthetic_credentials,
                "mock_providers": session.mock_providers,
                "created_by": session.created_by,
                "created_at": session.created_at,
                "stopped_at": session.stopped_at,
            },
            "validations": validations
                .iter()
                .map(|validation| json!({
                    "extension_id": validation.extension_id,
                    "version": validation.version,
                    "snapshot_digest": validation.snapshot_digest,
                    "outcome": validation.outcome,
                    "reason": validation.reason,
                    "file_count": validation.file_count,
                    "permission_count": validation.permission_count,
                    "estimated_context_tokens": validation.estimated_context_tokens,
                    "validated_by": validation.validated_by,
                    "created_at": validation.created_at,
                }))
                .collect::<Vec<_>>(),
        });
        let redacted = redactor
            .redact(&payload)
            .map_err(|_| ext_error("extension_redaction"))?;
        if !redacted.is_object() {
            return Err(ext_error("extension_redaction"));
        }
        Ok(canonical_json(&redacted))
    }

    /// Records one explicit redacted extension telemetry measurement.
    pub fn record_extension_telemetry(
        &mut self,
        draft: &ExtensionTelemetryDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionTelemetryRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(draft.project_id)?;
        validate_extension_telemetry_draft(draft).map_err(pure_error)?;
        let payload = json!({
            "project_id": draft.project_id,
            "task_id": draft.task_id,
            "kind": draft.kind,
            "outcome": draft.outcome,
            "extension_id": draft.extension_id,
            "version": draft.version,
            "item_count": draft.item_count,
            "estimated_context_tokens": draft.estimated_context_tokens,
            "label": draft.label,
        });
        redact_unchanged(redactor, &payload, "extension_redaction")?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO extension_telemetry_events
                (project_id, task_id, kind, outcome, extension_id, version, item_count,
                 estimated_context_tokens, measurement_label, body_collected,
                 external_requests_issued, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, 0, ?10)",
            params![
                draft.project_id,
                draft.task_id.unwrap_or(""),
                draft.kind,
                draft.outcome,
                draft.extension_id.unwrap_or(""),
                draft.version.unwrap_or(""),
                i64::from(draft.item_count),
                i64::from(draft.estimated_context_tokens),
                draft.label,
                now,
            ],
        )?;
        let telemetry_seq = tx.last_insert_rowid();
        let record = load_telemetry_by_seq(&tx, telemetry_seq)?;
        tx.commit()?;
        Ok(record)
    }

    pub fn list_extension_telemetry(
        &self,
        project_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<ExtensionTelemetryRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        if after_seq < 0 || limit == 0 || limit > 256 {
            return Err(ext_error("extension_telemetry_limit"));
        }
        let mut stmt = self.conn.prepare(&format!(
            "{TELEMETRY_SELECT} WHERE project_id = ?1 AND telemetry_seq > ?2
             ORDER BY telemetry_seq ASC LIMIT ?3"
        ))?;
        let raw = stmt
            .query_map(params![project_id, after_seq, limit], |row| {
                Ok(decode_telemetry_row(row))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        raw.into_iter().collect()
    }

    /// Uncapped checked summary over every project telemetry row.
    pub fn extension_telemetry_summary(
        &self,
        project_id: &str,
    ) -> Result<ExtensionTelemetrySummary, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        let mut stmt = self.conn.prepare(&format!(
            "{TELEMETRY_SELECT} WHERE project_id = ?1 ORDER BY telemetry_seq ASC"
        ))?;
        let raw = stmt
            .query_map(params![project_id], |row| Ok(decode_telemetry_row(row)))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut summary = ExtensionTelemetrySummary::empty();
        for row in raw {
            let record = row?;
            summary
                .add_row(
                    &record.kind,
                    &record.outcome,
                    &record.label,
                    u64::from(record.item_count),
                    u64::from(record.estimated_context_tokens),
                )
                .map_err(pure_error)?;
        }
        Ok(summary)
    }

    pub fn prune_extension_telemetry(
        &mut self,
        request: &ExtensionTelemetryPruneRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionTelemetryPruneOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_actor(request.actor)?;
        if request.before_unix_seconds <= 0 {
            return Err(ext_error("extension_telemetry_limit"));
        }
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "actor": request.actor,
                "before_unix_seconds": request.before_unix_seconds,
            }),
            "extension_redaction",
        )?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed = tx.execute(
            "DELETE FROM extension_telemetry_events
             WHERE project_id = ?1 AND created_at < ?2",
            params![request.project_id, request.before_unix_seconds],
        )?;
        tx.commit()?;
        Ok(ExtensionTelemetryPruneOutcome {
            project_id: request.project_id.to_string(),
            removed,
            pruned_at: clock.now_unix_seconds(),
        })
    }

    /// Fixed default-off WP10 telemetry boundary status probe.
    pub fn extension_telemetry_status(&self) -> Result<ExtensionTelemetryStatus, StorageError> {
        require_extension_schema(&self.conn)?;
        Ok(pure_telemetry_status())
    }
}

fn sdk_definition_json(definition: &SdkDescriptorDefinition) -> String {
    canonical_json(&json!({
        "schema_version": definition.schema_version,
        "sdk": definition.sdk.as_str(),
        "protocol_version": definition.protocol_version,
        "capabilities": definition.capabilities,
        "package_name": definition.package_name,
        "python_core_required": definition.python_core_required,
    }))
}

fn provenance_canonical_json(definition: &ProvenanceDefinition) -> String {
    let mut value = json!({
        "schema_version": definition.schema_version,
        "trust_class": definition.trust_class.as_str(),
        "source": {
            "kind": definition.source.kind.as_str(),
            "reference": definition.source.reference,
        },
        "integrity_digest": definition.integrity_digest,
        "dependency_provenance": definition.dependency_provenance.iter().map(|dependency| json!({
            "id": dependency.id,
            "version": dependency.version,
            "integrity_digest": dependency.integrity_digest,
        })).collect::<Vec<_>>(),
        "license": definition.license,
        "signatures": definition.signatures,
        "local_edited": definition.local_edited,
    });
    if let Some(revision) = &definition.revision {
        value["revision"] = json!(revision);
    }
    if let Some(base_digest) = &definition.base_digest {
        value["base_digest"] = json!(base_digest);
    }
    if let Some(publisher) = &definition.publisher {
        value["publisher"] = json!(publisher);
    }
    canonical_json(&value)
}

fn provenance_dependencies_json(definition: &ProvenanceDefinition) -> String {
    let dependencies: Vec<Value> = definition
        .dependency_provenance
        .iter()
        .map(|dependency| {
            json!({
                "id": dependency.id,
                "version": dependency.version,
                "integrity_digest": dependency.integrity_digest,
            })
        })
        .collect();
    canonical_json(&json!(dependencies))
}

fn advisory_definition_json(definition: &AdvisoryDefinition) -> String {
    let mut value = json!({
        "schema_version": 1,
        "advisory_id": definition.advisory_id,
        "kind": definition.kind.as_str(),
        "extension_id": definition.extension_id,
        "version": definition.version,
        "severity": definition.severity.as_str(),
        "reason": definition.reason,
        "issuer": definition.issuer,
    });
    if let Some(digest) = &definition.integrity_digest {
        value["integrity_digest"] = json!(digest);
    }
    canonical_json(&value)
}

fn load_compatibility_by_seq(
    conn: &Connection,
    assessment_seq: i64,
) -> Result<ExtensionCompatibilityRecord, StorageError> {
    conn.query_row(
        &format!("{COMPATIBILITY_SELECT} WHERE assessment_seq = ?1"),
        params![assessment_seq],
        |row| Ok(decode_compatibility_row(row)),
    )?
}

fn load_provenance_by_seq(
    conn: &Connection,
    provenance_seq: i64,
) -> Result<ExtensionProvenanceRecord, StorageError> {
    conn.query_row(
        &format!("{PROVENANCE_SELECT} WHERE provenance_seq = ?1"),
        params![provenance_seq],
        |row| Ok(decode_provenance_row(row)),
    )?
}

fn load_advisory_by_seq(
    conn: &Connection,
    advisory_seq: i64,
) -> Result<ExtensionAdvisoryRecord, StorageError> {
    conn.query_row(
        &format!("{ADVISORY_SELECT} WHERE advisory_seq = ?1"),
        params![advisory_seq],
        |row| Ok(decode_advisory_row(row)),
    )?
}

fn load_registry_by_seq(
    conn: &Connection,
    registry_seq: i64,
) -> Result<ExtensionRegistryRecord, StorageError> {
    conn.query_row(
        &format!("{REGISTRY_SELECT} WHERE registry_seq = ?1"),
        params![registry_seq],
        |row| Ok(decode_registry_row(row)),
    )?
}

fn load_sdk_by_seq(conn: &Connection, sdk_seq: i64) -> Result<ExtensionSdkRecord, StorageError> {
    conn.query_row(
        &format!("{SDK_SELECT} WHERE sdk_seq = ?1"),
        params![sdk_seq],
        |row| Ok(decode_sdk_row(row)),
    )?
}

fn load_dev_session_by_seq(
    conn: &Connection,
    session_seq: i64,
) -> Result<ExtensionDevSessionRecord, StorageError> {
    conn.query_row(
        &format!("{DEV_SESSION_SELECT} WHERE session_seq = ?1"),
        params![session_seq],
        |row| Ok(decode_dev_session_row(row)),
    )?
}

fn load_dev_validation_by_seq(
    conn: &Connection,
    validation_seq: i64,
) -> Result<ExtensionDevValidationRecord, StorageError> {
    conn.query_row(
        &format!("{DEV_VALIDATION_SELECT} WHERE validation_seq = ?1"),
        params![validation_seq],
        |row| Ok(decode_dev_validation_row(row)),
    )?
}

fn load_telemetry_by_seq(
    conn: &Connection,
    telemetry_seq: i64,
) -> Result<ExtensionTelemetryRecord, StorageError> {
    conn.query_row(
        &format!("{TELEMETRY_SELECT} WHERE telemetry_seq = ?1"),
        params![telemetry_seq],
        |row| Ok(decode_telemetry_row(row)),
    )?
}

// Keep unused advisory severity/kind imports explicit for the decoder.
#[allow(dead_code)]
fn _advisory_vocabulary_used(
    severity: AdvisorySeverity,
    kind: AdvisoryKind,
) -> (&'static str, &'static str) {
    (severity.as_str(), kind.as_str())
}

#[allow(dead_code)]
fn _provenance_source_used(kind: ProvenanceSourceKind) -> &'static str {
    kind.as_str()
}
