//! WP08 knowledge and memory model: separated knowledge layers, provenance,
//! preference promotion, contradiction flags and authorization rules.
//!
//! Everything here is pure and deterministic: no clock read, no sleep, no
//! provider, model, embedding, vector or network call.

use serde::{Deserialize, Serialize};

use crate::KnowledgeError;
use crate::index::{IndexEntry, IndexEntryKind};

pub const MAX_KNOWLEDGE_TOKEN_CHARS: usize = 128;
pub const MAX_KNOWLEDGE_TITLE_CHARS: usize = 128;
pub const MAX_KNOWLEDGE_CONTENT_BYTES: usize = 8_192;
pub const MAX_KNOWLEDGE_SOURCES: usize = 16;
pub const MAX_KNOWLEDGE_SOURCE_PATH_CHARS: usize = 256;
pub const MAX_KNOWLEDGE_SOURCE_REVISION_CHARS: usize = 128;
pub const MAX_KNOWLEDGE_REPETITIONS: u32 = 1_000;
pub const MAX_KNOWLEDGE_APPROVAL_REF_CHARS: usize = 128;
pub const MAX_EXPERIENCE_MAX_AGE_SECONDS: u32 = 31_536_000;

pub const KNOWLEDGE_LAYER_ORDER: [KnowledgeLayer; 6] = [
    KnowledgeLayer::GlobalMemory,
    KnowledgeLayer::ProjectKnowledge,
    KnowledgeLayer::RetainedTaskState,
    KnowledgeLayer::TemporarySessionContext,
    KnowledgeLayer::AgentAssignmentContext,
    KnowledgeLayer::RetainedArtifact,
];

pub const KNOWLEDGE_ORIGIN_ORDER: [KnowledgeOrigin; 2] =
    [KnowledgeOrigin::Explicit, KnowledgeOrigin::Inferred];

pub const VERIFICATION_STATUS_ORDER: [VerificationStatus; 4] = [
    VerificationStatus::Unverified,
    VerificationStatus::Verified,
    VerificationStatus::Contradicted,
    VerificationStatus::Stale,
];

pub const SENSITIVITY_ORDER: [Sensitivity; 4] = [
    Sensitivity::Public,
    Sensitivity::Internal,
    Sensitivity::Sensitive,
    Sensitivity::Restricted,
];

pub const RETENTION_CLASS_ORDER: [RetentionClass; 4] = [
    RetentionClass::Session,
    RetentionClass::Task,
    RetentionClass::Project,
    RetentionClass::Persistent,
];

pub const MEMORY_KIND_ORDER: [MemoryKind; 6] = [
    MemoryKind::Preference,
    MemoryKind::TemporaryInstruction,
    MemoryKind::Convention,
    MemoryKind::Procedure,
    MemoryKind::Fact,
    MemoryKind::Experience,
];

pub const EXPERIENCE_OUTCOME_ORDER: [ExperienceOutcome; 3] = [
    ExperienceOutcome::VerifiedSolution,
    ExperienceOutcome::FailedApproach,
    ExperienceOutcome::RootCause,
];

pub const ROOT_CAUSE_ORDER: [RootCause; 16] = [
    RootCause::Reasoning,
    RootCause::Capability,
    RootCause::Context,
    RootCause::Compression,
    RootCause::Retrieval,
    RootCause::Tool,
    RootCause::Provider,
    RootCause::Infrastructure,
    RootCause::Authentication,
    RootCause::Quota,
    RootCause::Budget,
    RootCause::Input,
    RootCause::Planning,
    RootCause::Verification,
    RootCause::Policy,
    RootCause::ExternalDependency,
];

pub const KNOWLEDGE_FLAG_ORDER: [KnowledgeFlag; 6] = [
    KnowledgeFlag::Duplicate,
    KnowledgeFlag::Conflict,
    KnowledgeFlag::StaleFact,
    KnowledgeFlag::WeakProvenance,
    KnowledgeFlag::BrokenReference,
    KnowledgeFlag::UnresolvedContradiction,
];

pub const PREFERENCE_ACTION_ORDER: [PreferenceAction; 3] = [
    PreferenceAction::SaveGlobally,
    PreferenceAction::SaveForProject,
    PreferenceAction::Ignore,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeLayer {
    GlobalMemory,
    ProjectKnowledge,
    RetainedTaskState,
    TemporarySessionContext,
    AgentAssignmentContext,
    RetainedArtifact,
}

impl KnowledgeLayer {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GlobalMemory => "global_memory",
            Self::ProjectKnowledge => "project_knowledge",
            Self::RetainedTaskState => "retained_task_state",
            Self::TemporarySessionContext => "temporary_session_context",
            Self::AgentAssignmentContext => "agent_assignment_context",
            Self::RetainedArtifact => "retained_artifact",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        KNOWLEDGE_LAYER_ORDER
            .into_iter()
            .find(|layer| layer.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeOrigin {
    Explicit,
    Inferred,
}

impl KnowledgeOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Explicit => "explicit",
            Self::Inferred => "inferred",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        KNOWLEDGE_ORIGIN_ORDER
            .into_iter()
            .find(|origin| origin.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationStatus {
    Unverified,
    Verified,
    Contradicted,
    Stale,
}

impl VerificationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unverified => "unverified",
            Self::Verified => "verified",
            Self::Contradicted => "contradicted",
            Self::Stale => "stale",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        VERIFICATION_STATUS_ORDER
            .into_iter()
            .find(|status| status.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sensitivity {
    Public,
    Internal,
    Sensitive,
    Restricted,
}

impl Sensitivity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
            Self::Sensitive => "sensitive",
            Self::Restricted => "restricted",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        SENSITIVITY_ORDER
            .into_iter()
            .find(|level| level.as_str() == value)
    }

    pub fn is_restricted(self) -> bool {
        matches!(self, Self::Sensitive | Self::Restricted)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetentionClass {
    Session,
    Task,
    Project,
    Persistent,
}

impl RetentionClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Task => "task",
            Self::Project => "project",
            Self::Persistent => "persistent",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        RETENTION_CLASS_ORDER
            .into_iter()
            .find(|class| class.as_str() == value)
    }
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    Preference,
    TemporaryInstruction,
    Convention,
    Procedure,
    #[default]
    Fact,
    Experience,
}

impl MemoryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Preference => "preference",
            Self::TemporaryInstruction => "temporary_instruction",
            Self::Convention => "convention",
            Self::Procedure => "procedure",
            Self::Fact => "fact",
            Self::Experience => "experience",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        MEMORY_KIND_ORDER
            .into_iter()
            .find(|kind| kind.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExperienceOutcome {
    VerifiedSolution,
    FailedApproach,
    RootCause,
}

impl ExperienceOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::VerifiedSolution => "verified_solution",
            Self::FailedApproach => "failed_approach",
            Self::RootCause => "root_cause",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        EXPERIENCE_OUTCOME_ORDER
            .into_iter()
            .find(|outcome| outcome.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RootCause {
    Reasoning,
    Capability,
    Context,
    Compression,
    Retrieval,
    Tool,
    Provider,
    Infrastructure,
    Authentication,
    Quota,
    Budget,
    Input,
    Planning,
    Verification,
    Policy,
    ExternalDependency,
}

impl RootCause {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reasoning => "reasoning",
            Self::Capability => "capability",
            Self::Context => "context",
            Self::Compression => "compression",
            Self::Retrieval => "retrieval",
            Self::Tool => "tool",
            Self::Provider => "provider",
            Self::Infrastructure => "infrastructure",
            Self::Authentication => "authentication",
            Self::Quota => "quota",
            Self::Budget => "budget",
            Self::Input => "input",
            Self::Planning => "planning",
            Self::Verification => "verification",
            Self::Policy => "policy",
            Self::ExternalDependency => "external_dependency",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        ROOT_CAUSE_ORDER
            .into_iter()
            .find(|cause| cause.as_str() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExperienceDetails {
    pub outcome: ExperienceOutcome,
    pub root_cause: Option<RootCause>,
    pub max_age_seconds: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeFlag {
    Duplicate,
    Conflict,
    StaleFact,
    WeakProvenance,
    BrokenReference,
    UnresolvedContradiction,
}

impl KnowledgeFlag {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Duplicate => "duplicate",
            Self::Conflict => "conflict",
            Self::StaleFact => "stale_fact",
            Self::WeakProvenance => "weak_provenance",
            Self::BrokenReference => "broken_reference",
            Self::UnresolvedContradiction => "unresolved_contradiction",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnowledgeSource {
    pub path: String,
    pub revision: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnowledgeRecord {
    pub project_id: String,
    pub knowledge_id: String,
    pub layer: KnowledgeLayer,
    pub scope_id: String,
    pub origin: KnowledgeOrigin,
    #[serde(default)]
    pub memory_kind: MemoryKind,
    pub title: String,
    pub content: String,
    pub verification: VerificationStatus,
    pub confidence_percent: u8,
    pub sensitivity: Sensitivity,
    pub retention: RetentionClass,
    pub revision: u64,
    pub sources: Vec<KnowledgeSource>,
    pub experience: Option<ExperienceDetails>,
    pub user_authored: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub expires_at: Option<i64>,
}

pub fn is_knowledge_token(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

pub fn has_no_control(value: &str) -> bool {
    !value.chars().any(char::is_control)
}

pub fn has_no_control_or_whitespace(value: &str) -> bool {
    !value
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
}

pub fn normalize_knowledge_text(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub fn validate_source_path(path: &str) -> bool {
    !path.is_empty()
        && path.chars().count() <= MAX_KNOWLEDGE_SOURCE_PATH_CHARS
        && has_no_control(path)
        && !path.starts_with('/')
        && !path
            .split('/')
            .any(|segment| segment == ".." || segment == ".")
}

pub fn validate_knowledge_record(record: &KnowledgeRecord) -> Result<(), KnowledgeError> {
    let input_error = || KnowledgeError::Rule("knowledge_input");
    if !is_knowledge_token(&record.project_id, MAX_KNOWLEDGE_TOKEN_CHARS)
        || !is_knowledge_token(&record.knowledge_id, MAX_KNOWLEDGE_TOKEN_CHARS)
        || !is_knowledge_token(&record.scope_id, MAX_KNOWLEDGE_TOKEN_CHARS)
    {
        return Err(input_error());
    }
    match record.layer {
        KnowledgeLayer::GlobalMemory => {
            if record.project_id != "global" || record.scope_id != "global" {
                return Err(input_error());
            }
        }
        _ => {
            if record.project_id == "global" {
                return Err(input_error());
            }
        }
    }
    if record.memory_kind == MemoryKind::TemporaryInstruction
        && (record.layer != KnowledgeLayer::TemporarySessionContext
            || record.retention != RetentionClass::Session)
    {
        return Err(input_error());
    }
    if record.title.trim().is_empty()
        || record.title.chars().count() > MAX_KNOWLEDGE_TITLE_CHARS
        || !has_no_control(&record.title)
    {
        return Err(input_error());
    }
    if record.content.trim().is_empty()
        || record.content.len() > MAX_KNOWLEDGE_CONTENT_BYTES
        || record.content.contains('\0')
        || !has_no_control_or_whitespace(&record.content)
    {
        return Err(input_error());
    }
    if record.confidence_percent > 100 || record.revision == 0 {
        return Err(input_error());
    }
    if record.sources.len() > MAX_KNOWLEDGE_SOURCES {
        return Err(input_error());
    }
    for source in &record.sources {
        if !validate_source_path(&source.path)
            || !is_knowledge_token(&source.revision, MAX_KNOWLEDGE_SOURCE_REVISION_CHARS)
        {
            return Err(input_error());
        }
    }
    if let Some(expires_at) = record.expires_at
        && expires_at <= record.created_at
    {
        return Err(input_error());
    }
    match record.memory_kind {
        MemoryKind::Experience => {
            let Some(details) = &record.experience else {
                return Err(input_error());
            };
            if details.max_age_seconds == 0
                || details.max_age_seconds > MAX_EXPERIENCE_MAX_AGE_SECONDS
            {
                return Err(input_error());
            }
            match details.outcome {
                ExperienceOutcome::RootCause => {
                    if details.root_cause.is_none() {
                        return Err(input_error());
                    }
                }
                ExperienceOutcome::VerifiedSolution | ExperienceOutcome::FailedApproach => {
                    if details.root_cause.is_some() {
                        return Err(input_error());
                    }
                }
            }
            if !matches!(
                record.layer,
                KnowledgeLayer::ProjectKnowledge | KnowledgeLayer::GlobalMemory
            ) {
                return Err(input_error());
            }
            if record.layer == KnowledgeLayer::GlobalMemory {
                if !record.sources.is_empty() {
                    return Err(input_error());
                }
            } else if record.sources.is_empty() {
                return Err(input_error());
            }
        }
        _ => {
            if record.experience.is_some() {
                return Err(input_error());
            }
        }
    }
    Ok(())
}

/// A verified experience record is source-invalid when any evidence reference
/// path is absent from the active scope file entries or its indexed revision
/// differs from the recorded source revision.
pub fn experience_source_invalid(record: &KnowledgeRecord, entries: &[IndexEntry]) -> bool {
    if record.memory_kind != MemoryKind::Experience {
        return false;
    }
    record.sources.iter().any(|source| {
        !entries.iter().any(|entry| {
            entry.kind == IndexEntryKind::File
                && entry.path == source.path
                && entry.revision == source.revision
        })
    })
}

/// A verified experience record is age-expired at the injected clock when the
/// time since its last recorded change or verification reaches its bounded
/// configured maximum age.
pub fn experience_age_expired(record: &KnowledgeRecord, now_unix_seconds: i64) -> bool {
    if record.memory_kind != MemoryKind::Experience {
        return false;
    }
    let Some(details) = &record.experience else {
        return true;
    };
    let age = now_unix_seconds.saturating_sub(record.updated_at);
    age >= i64::from(details.max_age_seconds)
}

/// Flags duplicates, conflicts, stale facts, weak provenance and broken
/// references in a deterministic order. `indexed_paths` are the current
/// project index paths; a source path absent from it is a broken reference.
pub fn detect_knowledge_flags(
    records: &[KnowledgeRecord],
    indexed_paths: &[String],
) -> Vec<KnowledgeFlagRecord> {
    let mut flags: Vec<KnowledgeFlagRecord> = Vec::new();
    let mut sorted: Vec<&KnowledgeRecord> = records.iter().collect();
    sorted.sort_by(|a, b| {
        (a.project_id.as_str(), a.knowledge_id.as_str())
            .cmp(&(b.project_id.as_str(), b.knowledge_id.as_str()))
    });
    let normalized_name = |row: &KnowledgeRecord| normalize_knowledge_text(&row.title);
    let normalized_content = |row: &KnowledgeRecord| normalize_knowledge_text(&row.content);
    for (position, row) in sorted.iter().enumerate() {
        if row.verification == VerificationStatus::Stale {
            flags.push(KnowledgeFlagRecord {
                project_id: row.project_id.clone(),
                knowledge_id: row.knowledge_id.clone(),
                flag: KnowledgeFlag::StaleFact,
                detail: "verification_stale",
            });
        }
        if row.verification == VerificationStatus::Contradicted {
            flags.push(KnowledgeFlagRecord {
                project_id: row.project_id.clone(),
                knowledge_id: row.knowledge_id.clone(),
                flag: KnowledgeFlag::UnresolvedContradiction,
                detail: "verification_contradicted",
            });
        }
        if row.sources.is_empty()
            || (row.origin == KnowledgeOrigin::Inferred
                && row.verification == VerificationStatus::Unverified)
        {
            flags.push(KnowledgeFlagRecord {
                project_id: row.project_id.clone(),
                knowledge_id: row.knowledge_id.clone(),
                flag: KnowledgeFlag::WeakProvenance,
                detail: if row.sources.is_empty() {
                    "missing_sources"
                } else {
                    "inferred_unverified"
                },
            });
        }
        if row
            .sources
            .iter()
            .any(|source| !indexed_paths.iter().any(|path| path == &source.path))
        {
            flags.push(KnowledgeFlagRecord {
                project_id: row.project_id.clone(),
                knowledge_id: row.knowledge_id.clone(),
                flag: KnowledgeFlag::BrokenReference,
                detail: "source_path_missing",
            });
        }
        let mut duplicate = false;
        let mut conflict = false;
        for earlier in sorted[..position].iter().copied() {
            if earlier.project_id != row.project_id
                || earlier.layer != row.layer
                || earlier.scope_id != row.scope_id
                || normalized_name(earlier) != normalized_name(row)
            {
                continue;
            }
            if normalized_content(earlier) == normalized_content(row) {
                duplicate = true;
            } else {
                conflict = true;
            }
        }
        if duplicate {
            flags.push(KnowledgeFlagRecord {
                project_id: row.project_id.clone(),
                knowledge_id: row.knowledge_id.clone(),
                flag: KnowledgeFlag::Duplicate,
                detail: "same_scope_title_and_content",
            });
        }
        if conflict {
            flags.push(KnowledgeFlagRecord {
                project_id: row.project_id.clone(),
                knowledge_id: row.knowledge_id.clone(),
                flag: KnowledgeFlag::Conflict,
                detail: "same_scope_title_different_content",
            });
        }
    }
    flags.sort_by(|a, b| {
        (
            a.project_id.as_str(),
            a.knowledge_id.as_str(),
            a.flag,
            a.detail,
        )
            .cmp(&(
                b.project_id.as_str(),
                b.knowledge_id.as_str(),
                b.flag,
                b.detail,
            ))
    });
    flags
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnowledgeFlagRecord {
    pub project_id: String,
    pub knowledge_id: String,
    pub flag: KnowledgeFlag,
    pub detail: &'static str,
}

/// Misplaced project data is quarantined from unrelated retrieval and never
/// merged into another project's results. Global memory is the one deliberate
/// cross-project layer and must be requested explicitly.
pub fn is_quarantined_for_scope(record: &KnowledgeRecord, scope_project_id: &str) -> bool {
    if record.layer == KnowledgeLayer::GlobalMemory {
        return record.project_id != "global" || record.scope_id != "global";
    }
    record.project_id != scope_project_id
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreferenceSignal {
    pub text: String,
    pub explicit: bool,
    pub repetitions: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreferenceAction {
    SaveGlobally,
    SaveForProject,
    Ignore,
}

impl PreferenceAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SaveGlobally => "save_globally",
            Self::SaveForProject => "save_for_project",
            Self::Ignore => "ignore",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreferenceDecision {
    pub detected: bool,
    pub explicit: bool,
    pub repetitions: u32,
    pub actions: Vec<PreferenceAction>,
    pub default_action: PreferenceAction,
    pub label: &'static str,
}

/// Detects reusable preferences deterministically and always offers the three
/// Round 6 Q86 choices with Ignore as the default. Repetition never changes
/// the offered scope or promotes a project fact globally.
pub fn detect_preference(signal: &PreferenceSignal) -> Result<PreferenceDecision, KnowledgeError> {
    let input_error = || KnowledgeError::Rule("knowledge_input");
    if signal.text.trim().is_empty()
        || signal.text.chars().count() > MAX_KNOWLEDGE_CONTENT_BYTES
        || !has_no_control_or_whitespace(&signal.text)
        || signal.repetitions > MAX_KNOWLEDGE_REPETITIONS
    {
        return Err(input_error());
    }
    let lower = normalize_knowledge_text(&signal.text);
    let detected = lower.starts_with("prefer ")
        || lower.starts_with("always ")
        || lower.starts_with("never ")
        || lower.starts_with("use ")
        || lower.contains(" preference")
        || lower.contains("convention:");
    Ok(PreferenceDecision {
        detected,
        explicit: signal.explicit,
        repetitions: signal.repetitions,
        actions: PREFERENCE_ACTION_ORDER.to_vec(),
        default_action: PreferenceAction::Ignore,
        label: if detected {
            "preference_detected"
        } else {
            "preference_not_detected"
        },
    })
}

/// Maps an explicit user choice to a storage layer/scope key. Ignore stores
/// nothing; Save for this project stays project-scoped; Save globally targets
/// the deliberate global memory layer.
pub fn preference_target(
    action: PreferenceAction,
    project_id: &str,
) -> Result<Option<(KnowledgeLayer, String)>, KnowledgeError> {
    if !is_knowledge_token(project_id, MAX_KNOWLEDGE_TOKEN_CHARS) {
        return Err(KnowledgeError::Rule("knowledge_input"));
    }
    match action {
        PreferenceAction::Ignore => Ok(None),
        PreferenceAction::SaveForProject => {
            if project_id == "global" {
                return Err(KnowledgeError::Rule("knowledge_input"));
            }
            Ok(Some((
                KnowledgeLayer::ProjectKnowledge,
                format!("project:{project_id}"),
            )))
        }
        PreferenceAction::SaveGlobally => {
            Ok(Some((KnowledgeLayer::GlobalMemory, "global".to_string())))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PromotionDecision {
    pub allowed: bool,
    pub label: &'static str,
    pub target_layer: KnowledgeLayer,
    pub origin: KnowledgeOrigin,
    pub explicit: bool,
    pub repetitions: u32,
}

/// Global promotion requires an explicit approval reference by default and
/// repetition never substitutes for it. The original origin (explicit or
/// inferred) is preserved instead of being rewritten.
pub fn evaluate_global_promotion(
    record: &KnowledgeRecord,
    approval_ref: Option<&str>,
    repetitions: u32,
) -> Result<PromotionDecision, KnowledgeError> {
    validate_knowledge_record(record)?;
    let input_error = || KnowledgeError::Rule("knowledge_input");
    if repetitions > MAX_KNOWLEDGE_REPETITIONS {
        return Err(input_error());
    }
    let approved = approval_ref
        .is_some_and(|value| is_knowledge_token(value, MAX_KNOWLEDGE_APPROVAL_REF_CHARS));
    Ok(PromotionDecision {
        allowed: approved,
        label: if approved {
            "global_promotion_approved"
        } else {
            "knowledge_global_promotion_requires_approval"
        },
        target_layer: KnowledgeLayer::GlobalMemory,
        origin: record.origin,
        explicit: record.origin == KnowledgeOrigin::Explicit,
        repetitions,
    })
}

/// Changing or deleting user-authored knowledge requires authorization;
/// derived index entries are not user-authored knowledge.
pub fn check_knowledge_change_authorized(
    record: &KnowledgeRecord,
    authorized: bool,
) -> Result<(), KnowledgeError> {
    if record.user_authored && !authorized {
        return Err(KnowledgeError::Rule(
            "knowledge_delete_authorization_required",
        ));
    }
    Ok(())
}
