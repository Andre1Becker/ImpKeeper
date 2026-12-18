//! Context profiles at global, project, agent and task scope (Round 6 Q94).
//! The ten decided profiles narrow through a strict broad-to-narrow chain
//! (`global` → `project` → `agent` → `task`); a narrower scope can disable an
//! enabled capability, lower the pressure ceiling or keep an invariant, never
//! enable a disabled capability, raise the ceiling or clear security, privacy
//! or preservation invariants.

use serde::{Deserialize, Serialize};

use crate::ContextError;

pub const MIN_PROFILE_PRESSURE_PERCENT: u8 = 1;
pub const MAX_PROFILE_PRESSURE_PERCENT: u8 = 95;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileScope {
    Global,
    Project,
    Agent,
    Task,
}

pub const PROFILE_SCOPES: [ProfileScope; 4] = [
    ProfileScope::Global,
    ProfileScope::Project,
    ProfileScope::Agent,
    ProfileScope::Task,
];

impl ProfileScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
            Self::Agent => "agent",
            Self::Task => "task",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        PROFILE_SCOPES
            .into_iter()
            .find(|scope| scope.as_str() == value)
    }

    pub fn rank(self) -> u8 {
        match self {
            Self::Global => 0,
            Self::Project => 1,
            Self::Agent => 2,
            Self::Task => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextProfileName {
    Automatic,
    MaximumQuality,
    Balanced,
    Economy,
    LocalOnly,
    Coding,
    Research,
    Infrastructure,
    Debug,
    Custom,
}

pub const CONTEXT_PROFILE_NAMES: [ContextProfileName; 10] = [
    ContextProfileName::Automatic,
    ContextProfileName::MaximumQuality,
    ContextProfileName::Balanced,
    ContextProfileName::Economy,
    ContextProfileName::LocalOnly,
    ContextProfileName::Coding,
    ContextProfileName::Research,
    ContextProfileName::Infrastructure,
    ContextProfileName::Debug,
    ContextProfileName::Custom,
];

impl ContextProfileName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::MaximumQuality => "maximum_quality",
            Self::Balanced => "balanced",
            Self::Economy => "economy",
            Self::LocalOnly => "local_only",
            Self::Coding => "coding",
            Self::Research => "research",
            Self::Infrastructure => "infrastructure",
            Self::Debug => "debug",
            Self::Custom => "custom",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        CONTEXT_PROFILE_NAMES
            .into_iter()
            .find(|name| name.as_str() == value)
    }

    pub fn is_custom(self) -> bool {
        self == Self::Custom
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileSettings {
    pub deterministic_filtering: bool,
    pub selective_retrieval: bool,
    pub semantic_compression: bool,
    pub allow_external_processing: bool,
    pub max_pressure_percent: u8,
    pub preserve_mandatory_context: bool,
    pub preserve_diagnostics_exactly: bool,
    pub require_authority_checks: bool,
}

fn settings(
    deterministic_filtering: bool,
    selective_retrieval: bool,
    semantic_compression: bool,
    allow_external_processing: bool,
    max_pressure_percent: u8,
) -> ProfileSettings {
    ProfileSettings {
        deterministic_filtering,
        selective_retrieval,
        semantic_compression,
        allow_external_processing,
        max_pressure_percent,
        preserve_mandatory_context: true,
        preserve_diagnostics_exactly: true,
        require_authority_checks: true,
    }
}

impl ProfileSettings {
    /// Baseline used when no profile is stored at any scope: the Automatic
    /// profile.
    pub fn baseline() -> Self {
        settings(true, true, true, true, MAX_PROFILE_PRESSURE_PERCENT)
    }
}

/// Validates settings shape and invariants in fixed order: a pressure
/// ceiling outside `1..=95` fails `context_profile_settings`; clearing any
/// security, privacy or preservation invariant fails
/// `context_profile_weakening`.
pub fn validate_profile_settings(settings: &ProfileSettings) -> Result<(), ContextError> {
    if !(MIN_PROFILE_PRESSURE_PERCENT..=MAX_PROFILE_PRESSURE_PERCENT)
        .contains(&settings.max_pressure_percent)
    {
        return Err(ContextError::Rule("context_profile_settings"));
    }
    if !settings.preserve_mandatory_context
        || !settings.preserve_diagnostics_exactly
        || !settings.require_authority_checks
    {
        return Err(ContextError::Rule("context_profile_weakening"));
    }
    Ok(())
}

/// Fixed built-in settings for the nine named profiles. `custom` has no
/// built-in table and requires caller-supplied settings.
pub fn builtin_profile_settings(name: ContextProfileName) -> Option<ProfileSettings> {
    Some(match name {
        ContextProfileName::Automatic => settings(true, true, true, true, 95),
        ContextProfileName::MaximumQuality => settings(true, true, false, true, 95),
        ContextProfileName::Balanced => settings(true, true, true, true, 85),
        ContextProfileName::Economy => settings(true, false, true, true, 75),
        ContextProfileName::LocalOnly => settings(true, true, true, false, 85),
        ContextProfileName::Coding => settings(true, true, true, true, 80),
        ContextProfileName::Research => settings(true, true, false, true, 85),
        ContextProfileName::Infrastructure => settings(true, false, true, true, 80),
        ContextProfileName::Debug => settings(true, true, false, true, 65),
        ContextProfileName::Custom => return None,
    })
}

/// Resolves the settings of a named profile. A named profile refuses
/// caller-supplied custom settings and `custom` requires them
/// (`context_profile_settings`).
pub fn profile_settings_for(
    name: ContextProfileName,
    custom: Option<ProfileSettings>,
) -> Result<ProfileSettings, ContextError> {
    if name.is_custom() {
        let chosen = custom.ok_or(ContextError::Rule("context_profile_settings"))?;
        validate_profile_settings(&chosen)?;
        Ok(chosen)
    } else {
        if custom.is_some() {
            return Err(ContextError::Rule("context_profile_settings"));
        }
        let builtin =
            builtin_profile_settings(name).ok_or(ContextError::Rule("context_profile_settings"))?;
        validate_profile_settings(&builtin)?;
        Ok(builtin)
    }
}

/// Strict narrowing used when a scope stores a profile: the requested
/// settings may disable capabilities, lower the pressure ceiling or keep
/// invariants, but may not enable a capability the broader scope disabled,
/// raise the pressure ceiling or clear an invariant
/// (`context_profile_weakening`).
pub fn narrow_profile_settings(
    base: &ProfileSettings,
    requested: &ProfileSettings,
) -> Result<ProfileSettings, ContextError> {
    validate_profile_settings(base)?;
    validate_profile_settings(requested)?;
    let weakened = (requested.deterministic_filtering && !base.deterministic_filtering)
        || (requested.selective_retrieval && !base.selective_retrieval)
        || (requested.semantic_compression && !base.semantic_compression)
        || (requested.allow_external_processing && !base.allow_external_processing)
        || requested.max_pressure_percent > base.max_pressure_percent;
    if weakened {
        return Err(ContextError::Rule("context_profile_weakening"));
    }
    Ok(*requested)
}

/// Strictest intersection used when resolving a stored scope chain: a
/// capability stays enabled only when every contributing scope enabled it
/// and the pressure ceiling is the lowest configured one.
pub fn intersect_profile_settings(
    base: &ProfileSettings,
    requested: &ProfileSettings,
) -> Result<ProfileSettings, ContextError> {
    validate_profile_settings(base)?;
    validate_profile_settings(requested)?;
    let resolved = ProfileSettings {
        deterministic_filtering: base.deterministic_filtering && requested.deterministic_filtering,
        selective_retrieval: base.selective_retrieval && requested.selective_retrieval,
        semantic_compression: base.semantic_compression && requested.semantic_compression,
        allow_external_processing: base.allow_external_processing
            && requested.allow_external_processing,
        max_pressure_percent: base
            .max_pressure_percent
            .min(requested.max_pressure_percent),
        preserve_mandatory_context: base.preserve_mandatory_context
            && requested.preserve_mandatory_context,
        preserve_diagnostics_exactly: base.preserve_diagnostics_exactly
            && requested.preserve_diagnostics_exactly,
        require_authority_checks: base.require_authority_checks
            && requested.require_authority_checks,
    };
    validate_profile_settings(&resolved)?;
    Ok(resolved)
}

/// Resolves an ordered broad-to-narrow chain of stored scope settings. Scopes
/// must be strictly increasing in the fixed global → project → agent → task
/// order (`context_profile_scope` otherwise); the result is the strictest
/// intersection starting from the Automatic baseline.
pub fn resolve_profile_chain(
    entries: &[(ProfileScope, ProfileSettings)],
) -> Result<ProfileSettings, ContextError> {
    let mut current = ProfileSettings::baseline();
    let mut previous_rank: Option<u8> = None;
    for (scope, settings) in entries {
        let rank = scope.rank();
        if previous_rank.is_some_and(|previous| rank <= previous) {
            return Err(ContextError::Rule("context_profile_scope"));
        }
        previous_rank = Some(rank);
        current = intersect_profile_settings(&current, settings)?;
    }
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_profiles_are_selectable_and_nine_builtins_match_recorded_table() {
        assert_eq!(CONTEXT_PROFILE_NAMES.len(), 10);
        let expected = [
            ("automatic", true, true, true, true, 95),
            ("maximum_quality", true, true, false, true, 95),
            ("balanced", true, true, true, true, 85),
            ("economy", true, false, true, true, 75),
            ("local_only", true, true, true, false, 85),
            ("coding", true, true, true, true, 80),
            ("research", true, true, false, true, 85),
            ("infrastructure", true, false, true, true, 80),
            ("debug", true, true, false, true, 65),
        ];
        for (label, f, r, c, e, p) in expected {
            let name = ContextProfileName::parse(label).expect("profile name");
            assert_eq!(name.as_str(), label);
            let builtin = profile_settings_for(name, None).expect("builtin");
            assert_eq!(
                builtin,
                settings(f, r, c, e, p),
                "profile {label} settings mismatch"
            );
            assert!(builtin.preserve_mandatory_context);
            assert!(builtin.preserve_diagnostics_exactly);
            assert!(builtin.require_authority_checks);
        }
        assert_eq!(
            profile_settings_for(ContextProfileName::Custom, None)
                .expect_err("custom needs settings")
                .label(),
            "context_profile_settings"
        );
        assert_eq!(
            profile_settings_for(
                ContextProfileName::Balanced,
                Some(settings(true, true, true, true, 50))
            )
            .expect_err("builtin refuses custom settings")
            .label(),
            "context_profile_settings"
        );
        assert_eq!(ContextProfileName::Custom.as_str(), "custom");
        assert!(ContextProfileName::parse("unknown").is_none());
        assert!(ProfileScope::parse("agent").is_some());
        assert!(ProfileScope::parse("request").is_none());
    }

    #[test]
    fn custom_settings_validate_shape_and_invariants() {
        let custom = settings(true, false, true, false, 50);
        assert_eq!(
            profile_settings_for(ContextProfileName::Custom, Some(custom)).expect("custom"),
            custom
        );
        let invalid_pressure = settings(true, true, true, true, 0);
        assert_eq!(
            profile_settings_for(ContextProfileName::Custom, Some(invalid_pressure))
                .expect_err("zero pressure")
                .label(),
            "context_profile_settings"
        );
        let too_high = settings(true, true, true, true, 96);
        assert_eq!(
            profile_settings_for(ContextProfileName::Custom, Some(too_high))
                .expect_err("above hard threshold")
                .label(),
            "context_profile_settings"
        );
        let mut no_mandatory = settings(true, true, true, true, 60);
        no_mandatory.preserve_mandatory_context = false;
        assert_eq!(
            profile_settings_for(ContextProfileName::Custom, Some(no_mandatory))
                .expect_err("mandatory invariant")
                .label(),
            "context_profile_weakening"
        );
        let mut no_diagnostics = settings(true, true, true, true, 60);
        no_diagnostics.preserve_diagnostics_exactly = false;
        assert_eq!(
            validate_profile_settings(&no_diagnostics)
                .expect_err("diagnostics invariant")
                .label(),
            "context_profile_weakening"
        );
        let mut no_authority = settings(true, true, true, true, 60);
        no_authority.require_authority_checks = false;
        assert_eq!(
            validate_profile_settings(&no_authority)
                .expect_err("authority invariant")
                .label(),
            "context_profile_weakening"
        );
    }

    #[test]
    fn narrower_scope_cannot_weaken_capabilities_ceiling_or_invariants() {
        let local = profile_settings_for(ContextProfileName::LocalOnly, None).expect("local");
        let balanced = profile_settings_for(ContextProfileName::Balanced, None).expect("balanced");
        assert_eq!(
            narrow_profile_settings(&local, &balanced)
                .expect_err("external cannot be re-enabled")
                .label(),
            "context_profile_weakening"
        );
        assert_eq!(
            narrow_profile_settings(&balanced, &local).expect("narrowing stays local"),
            local
        );

        let mut disabled_update = balanced;
        disabled_update.deterministic_filtering = false;
        let economy = profile_settings_for(ContextProfileName::Economy, None).expect("economy");
        let reenable = ProfileSettings {
            selective_retrieval: true,
            ..economy
        };
        assert_eq!(
            narrow_profile_settings(&disabled_update, &reenable)
                .expect_err("disabled capability stays disabled")
                .label(),
            "context_profile_weakening"
        );

        let strict_pressure = ProfileSettings {
            max_pressure_percent: 75,
            ..balanced
        };
        let looser_pressure = ProfileSettings {
            max_pressure_percent: 80,
            ..balanced
        };
        assert_eq!(
            narrow_profile_settings(&strict_pressure, &looser_pressure)
                .expect_err("pressure ceiling cannot be raised")
                .label(),
            "context_profile_weakening"
        );
        assert_eq!(
            narrow_profile_settings(&looser_pressure, &strict_pressure)
                .expect("lower ceiling narrows"),
            strict_pressure
        );

        let mut lowered = balanced;
        lowered.semantic_compression = false;
        let mut raised = lowered;
        raised.semantic_compression = true;
        assert_eq!(
            narrow_profile_settings(&lowered, &raised)
                .expect_err("compression cannot be re-enabled")
                .label(),
            "context_profile_weakening"
        );

        let mut weak_security = balanced;
        weak_security.require_authority_checks = false;
        assert_eq!(
            narrow_profile_settings(&balanced, &weak_security)
                .expect_err("invariant cannot be cleared")
                .label(),
            "context_profile_weakening"
        );
    }

    #[test]
    fn resolution_intersects_strictest_across_ordered_scopes() {
        let project = profile_settings_for(ContextProfileName::Balanced, None).expect("balanced");
        let agent = profile_settings_for(ContextProfileName::Economy, None).expect("economy");
        let task = profile_settings_for(ContextProfileName::LocalOnly, None).expect("local");
        let resolved = resolve_profile_chain(&[
            (ProfileScope::Global, ProfileSettings::baseline()),
            (ProfileScope::Project, project),
            (ProfileScope::Agent, agent),
            (ProfileScope::Task, task),
        ])
        .expect("resolve");
        assert!(!resolved.allow_external_processing);
        assert!(!resolved.selective_retrieval);
        assert_eq!(resolved.max_pressure_percent, 75);
        assert!(resolved.preserve_mandatory_context);

        // Skipping scopes is allowed while order stays strictly increasing.
        let sparse = resolve_profile_chain(&[
            (
                ProfileScope::Project,
                profile_settings_for(ContextProfileName::Balanced, None).expect("balanced"),
            ),
            (
                ProfileScope::Task,
                profile_settings_for(ContextProfileName::LocalOnly, None).expect("local"),
            ),
        ])
        .expect("sparse chain");
        assert!(!sparse.allow_external_processing);

        assert_eq!(
            resolve_profile_chain(&[
                (ProfileScope::Task, task),
                (ProfileScope::Global, ProfileSettings::baseline()),
            ])
            .expect_err("order")
            .label(),
            "context_profile_scope"
        );
        assert_eq!(
            resolve_profile_chain(&[
                (ProfileScope::Project, project),
                (ProfileScope::Project, project),
            ])
            .expect_err("duplicate")
            .label(),
            "context_profile_scope"
        );
        assert_eq!(
            resolve_profile_chain(&[]).expect("empty chain"),
            ProfileSettings::baseline()
        );
    }
}
