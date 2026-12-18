//! WP07 slice 4: authorized context-inspector source-section kinds and input
//! bounds. Inspector output excludes secrets, protected internals and private
//! reasoning by allowlist: only these ten source-section kinds exist.

use serde::{Deserialize, Serialize};

use crate::ContextError;

pub const MAX_INSPECTOR_SECTIONS: usize = 32;
pub const MAX_INSPECTOR_SECTION_NAME_CHARS: usize = 128;
pub const MAX_INSPECTOR_SECTION_DETAIL_CHARS: usize = 512;
pub const MAX_INSPECTOR_TOKEN_ESTIMATE: u64 = 1_000_000_000_000;

/// Authorized inspector source-section kinds in fixed order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InspectorSectionKind {
    Rules,
    Skills,
    Tools,
    Deduplication,
    Retrieval,
    Compression,
    Usage,
    Cache,
    Savings,
    Rotation,
}

pub const INSPECTOR_SECTION_KINDS: [InspectorSectionKind; 10] = [
    InspectorSectionKind::Rules,
    InspectorSectionKind::Skills,
    InspectorSectionKind::Tools,
    InspectorSectionKind::Deduplication,
    InspectorSectionKind::Retrieval,
    InspectorSectionKind::Compression,
    InspectorSectionKind::Usage,
    InspectorSectionKind::Cache,
    InspectorSectionKind::Savings,
    InspectorSectionKind::Rotation,
];

impl InspectorSectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rules => "rules",
            Self::Skills => "skills",
            Self::Tools => "tools",
            Self::Deduplication => "deduplication",
            Self::Retrieval => "retrieval",
            Self::Compression => "compression",
            Self::Usage => "usage",
            Self::Cache => "cache",
            Self::Savings => "savings",
            Self::Rotation => "rotation",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        INSPECTOR_SECTION_KINDS
            .into_iter()
            .find(|kind| kind.as_str() == value)
    }

    pub fn order(self) -> u8 {
        INSPECTOR_SECTION_KINDS
            .iter()
            .position(|kind| *kind == self)
            .unwrap_or(0) as u8
    }
}

/// Validates one declared inspector source section's shape and bounds.
pub fn validate_inspector_section_input(
    name: &str,
    detail: &str,
    token_estimate: Option<u64>,
) -> Result<(), ContextError> {
    if name.is_empty()
        || name.chars().count() > MAX_INSPECTOR_SECTION_NAME_CHARS
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'))
    {
        return Err(ContextError::Rule("context_inspector_input"));
    }
    if detail.is_empty()
        || detail.chars().count() > MAX_INSPECTOR_SECTION_DETAIL_CHARS
        || detail.chars().any(char::is_control)
    {
        return Err(ContextError::Rule("context_inspector_input"));
    }
    if let Some(estimate) = token_estimate
        && estimate > MAX_INSPECTOR_TOKEN_ESTIMATE
    {
        return Err(ContextError::Rule("context_inspector_input"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspector_kinds_are_a_fixed_allowlist() {
        assert_eq!(INSPECTOR_SECTION_KINDS.len(), 10);
        for (index, kind) in INSPECTOR_SECTION_KINDS.into_iter().enumerate() {
            assert_eq!(kind.as_str(), kind.as_str());
            assert_eq!(InspectorSectionKind::parse(kind.as_str()), Some(kind));
            assert_eq!(kind.order() as usize, index);
        }
        assert_eq!(InspectorSectionKind::parse("hidden_reasoning"), None);
        assert_eq!(InspectorSectionKind::parse("secrets"), None);
    }

    #[test]
    fn inspector_section_input_bounds_fail_closed() {
        assert!(
            validate_inspector_section_input("rules-1", "active rules summary", Some(10)).is_ok()
        );
        for (name, detail, estimate) in [
            ("", "detail", None),
            ("bad name", "detail", None),
            ("rules-1", "", None),
            ("rules-1", "line\nbreak", None),
            (
                "rules-1",
                &"x".repeat(MAX_INSPECTOR_SECTION_DETAIL_CHARS + 1),
                None,
            ),
            ("rules-1", "detail", Some(MAX_INSPECTOR_TOKEN_ESTIMATE + 1)),
        ] {
            assert_eq!(
                validate_inspector_section_input(name, detail, estimate)
                    .err()
                    .map(|error| error.label()),
                Some("context_inspector_input")
            );
        }
        let max_name = "a".repeat(MAX_INSPECTOR_SECTION_NAME_CHARS);
        assert!(validate_inspector_section_input(&max_name, "detail", None).is_ok());
        let long_name = "a".repeat(MAX_INSPECTOR_SECTION_NAME_CHARS + 1);
        assert_eq!(
            validate_inspector_section_input(&long_name, "detail", None)
                .err()
                .map(|error| error.label()),
            Some("context_inspector_input")
        );
        let max_detail = "x".repeat(MAX_INSPECTOR_SECTION_DETAIL_CHARS);
        assert!(validate_inspector_section_input("rules-1", &max_detail, None).is_ok());
        assert!(
            validate_inspector_section_input(
                "rules-1",
                "detail",
                Some(MAX_INSPECTOR_TOKEN_ESTIMATE)
            )
            .is_ok()
        );
    }
}
