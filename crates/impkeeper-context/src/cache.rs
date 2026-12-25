//! WP07 slice 4: deterministic stable-before-volatile context ordering,
//! provider cache-control planning, cache-reuse refusal when current rules,
//! permissions or instructions changed, and labelled cache measurement.
//!
//! Everything here is pure: no clock read, no sleep, no provider, model,
//! worker or network call, and no cache value is ever invented.

use serde::{Deserialize, Serialize};

use crate::ContextError;

pub const MAX_CONTEXT_SECTIONS: usize = 32;
pub const MAX_CONTEXT_SECTION_ID_CHARS: usize = 128;
pub const MAX_CONTEXT_SECTION_BYTES: usize = 4_096;
pub const MAX_CACHE_TOKENS: u64 = 1_000_000_000_000;

/// Stability class of a context section. Stable instructions and tool
/// definitions precede project rules, task-specific data and volatile data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionStability {
    StableInstructions,
    ToolDefinitions,
    ProjectRules,
    TaskSpecific,
    Volatile,
}

impl SectionStability {
    pub fn rank(self) -> u8 {
        match self {
            Self::StableInstructions => 0,
            Self::ToolDefinitions => 1,
            Self::ProjectRules => 2,
            Self::TaskSpecific => 3,
            Self::Volatile => 4,
        }
    }
}

/// Authorized context section kinds in their fixed stability and tie-break
/// order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextSectionKind {
    Instructions,
    ToolDefinition,
    ProjectRule,
    TaskState,
    RecentConversation,
    ToolResult,
}

pub const CONTEXT_SECTION_KINDS: [ContextSectionKind; 6] = [
    ContextSectionKind::Instructions,
    ContextSectionKind::ToolDefinition,
    ContextSectionKind::ProjectRule,
    ContextSectionKind::TaskState,
    ContextSectionKind::RecentConversation,
    ContextSectionKind::ToolResult,
];

impl ContextSectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Instructions => "instructions",
            Self::ToolDefinition => "tool_definition",
            Self::ProjectRule => "project_rule",
            Self::TaskState => "task_state",
            Self::RecentConversation => "recent_conversation",
            Self::ToolResult => "tool_result",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        CONTEXT_SECTION_KINDS
            .into_iter()
            .find(|kind| kind.as_str() == value)
    }

    pub fn stability(self) -> SectionStability {
        match self {
            Self::Instructions => SectionStability::StableInstructions,
            Self::ToolDefinition => SectionStability::ToolDefinitions,
            Self::ProjectRule => SectionStability::ProjectRules,
            Self::TaskState => SectionStability::TaskSpecific,
            Self::RecentConversation | Self::ToolResult => SectionStability::Volatile,
        }
    }

    fn order(self) -> u8 {
        CONTEXT_SECTION_KINDS
            .iter()
            .position(|kind| *kind == self)
            .unwrap_or(0) as u8
    }

    /// Stable instructions and tool definitions form the cacheable stable
    /// prefix; everything else stays after it.
    pub fn in_stable_prefix(self) -> bool {
        matches!(self, Self::Instructions | Self::ToolDefinition)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextSection {
    pub kind: ContextSectionKind,
    pub section_id: String,
    pub content: String,
}

/// Provider cache-control mechanism planned for the ordered serialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheControlKind {
    ExplicitPrefix,
    AutomaticPrefix,
}

impl CacheControlKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExplicitPrefix => "explicit_prefix",
            Self::AutomaticPrefix => "automatic_prefix",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrderedSectionSummary {
    pub kind: ContextSectionKind,
    pub section_id: String,
    pub stability: SectionStability,
    pub in_stable_prefix: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrderedContext {
    pub order: Vec<OrderedSectionSummary>,
    pub serialized: String,
    pub stable_prefix_bytes: usize,
    pub cache_control: CacheControlKind,
}

fn validate_section_id(section_id: &str) -> Result<(), ContextError> {
    if section_id.is_empty()
        || section_id.chars().count() > MAX_CONTEXT_SECTION_ID_CHARS
        || !section_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'))
    {
        return Err(ContextError::Rule("context_section_input"));
    }
    Ok(())
}

fn validate_section_content(content: &str) -> Result<(), ContextError> {
    if content.is_empty()
        || content.len() > MAX_CONTEXT_SECTION_BYTES
        || content
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(ContextError::Rule("context_section_input"));
    }
    Ok(())
}

/// Orders sections stable-before-volatile regardless of caller input order,
/// serializes them deterministically and marks the stable prefix boundary.
/// Any shape or bound violation fails closed with `context_section_input`.
pub fn order_context_sections(
    sections: &[ContextSection],
    supports_explicit_cache_control: bool,
) -> Result<OrderedContext, ContextError> {
    if sections.is_empty() || sections.len() > MAX_CONTEXT_SECTIONS {
        return Err(ContextError::Rule("context_section_input"));
    }
    let mut seen: Vec<&str> = Vec::with_capacity(sections.len());
    for section in sections {
        validate_section_id(&section.section_id)?;
        validate_section_content(&section.content)?;
        if seen.contains(&section.section_id.as_str()) {
            return Err(ContextError::Rule("context_section_input"));
        }
        seen.push(section.section_id.as_str());
    }
    let mut ordered_indices: Vec<usize> = (0..sections.len()).collect();
    ordered_indices.sort_by(|left, right| {
        let a = &sections[*left];
        let b = &sections[*right];
        (
            a.kind.stability().rank(),
            a.kind.order(),
            a.section_id.as_str(),
        )
            .cmp(&(
                b.kind.stability().rank(),
                b.kind.order(),
                b.section_id.as_str(),
            ))
    });
    let mut serialized = String::new();
    let mut order = Vec::with_capacity(sections.len());
    let mut stable_prefix_bytes = 0usize;
    for index in ordered_indices {
        let section = &sections[index];
        let entry = format!(
            "{}|{}|{}\n{}\n",
            section.kind.as_str(),
            section.section_id,
            section.content.len(),
            section.content
        );
        serialized.push_str(&entry);
        if section.kind.in_stable_prefix() {
            stable_prefix_bytes += entry.len();
        }
        order.push(OrderedSectionSummary {
            kind: section.kind,
            section_id: section.section_id.clone(),
            stability: section.kind.stability(),
            in_stable_prefix: section.kind.in_stable_prefix(),
        });
    }
    Ok(OrderedContext {
        order,
        serialized,
        stable_prefix_bytes,
        cache_control: if supports_explicit_cache_control {
            CacheControlKind::ExplicitPrefix
        } else {
            CacheControlKind::AutomaticPrefix
        },
    })
}

/// Fixed cache-reuse refusal labels in precedence order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheReuseReason {
    InstructionsChanged,
    RulesChanged,
    PermissionsChanged,
    PrefixChanged,
    Allowed,
}

impl CacheReuseReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InstructionsChanged => "cache_instructions_changed",
            Self::RulesChanged => "cache_rules_changed",
            Self::PermissionsChanged => "cache_permissions_changed",
            Self::PrefixChanged => "cache_prefix_changed",
            Self::Allowed => "cache_reuse_allowed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CacheReuseInput {
    pub cached_prefix_sha256: String,
    pub current_prefix_sha256: String,
    pub cached_instructions_sha256: String,
    pub current_instructions_sha256: String,
    pub cached_rules_sha256: String,
    pub current_rules_sha256: String,
    pub cached_permissions_sha256: String,
    pub current_permissions_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CacheReuseDecision {
    pub reusable: bool,
    pub reason: CacheReuseReason,
    pub label: String,
}

fn validate_digest(value: &str) -> Result<(), ContextError> {
    if value.len() != 64
        || !value
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    {
        return Err(ContextError::Rule("context_cache_input"));
    }
    Ok(())
}

/// Cache reuse is allowed only when current instructions, rules, permissions
/// and the stable prefix digest all match the cached state. Any authority or
/// instruction change refuses reuse before a matching prefix can allow it.
pub fn check_cache_reuse(input: &CacheReuseInput) -> Result<CacheReuseDecision, ContextError> {
    for digest in [
        &input.cached_prefix_sha256,
        &input.current_prefix_sha256,
        &input.cached_instructions_sha256,
        &input.current_instructions_sha256,
        &input.cached_rules_sha256,
        &input.current_rules_sha256,
        &input.cached_permissions_sha256,
        &input.current_permissions_sha256,
    ] {
        validate_digest(digest)?;
    }
    let reason = if input.cached_instructions_sha256 != input.current_instructions_sha256 {
        CacheReuseReason::InstructionsChanged
    } else if input.cached_rules_sha256 != input.current_rules_sha256 {
        CacheReuseReason::RulesChanged
    } else if input.cached_permissions_sha256 != input.current_permissions_sha256 {
        CacheReuseReason::PermissionsChanged
    } else if input.cached_prefix_sha256 != input.current_prefix_sha256 {
        CacheReuseReason::PrefixChanged
    } else {
        CacheReuseReason::Allowed
    };
    Ok(CacheReuseDecision {
        reusable: reason == CacheReuseReason::Allowed,
        reason,
        label: reason.as_str().to_string(),
    })
}

/// Provider-reported cache token counts for one observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderCacheReport {
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub uncached_input_tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CacheMeasurementInput {
    pub reported: Option<ProviderCacheReport>,
    pub estimated_input_tokens: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheMeasurementLabel {
    ProviderReported,
    Estimated,
}

impl CacheMeasurementLabel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProviderReported => "provider_reported",
            Self::Estimated => "estimated",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CacheMeasurement {
    pub label: CacheMeasurementLabel,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub uncached_input_tokens: Option<u64>,
    pub estimated_input_tokens: Option<u64>,
    pub cache_hit_rate_percent: Option<u64>,
}

impl CacheMeasurement {
    pub fn provider_input_tokens(&self) -> Option<u64> {
        match (
            self.cache_read_tokens,
            self.cache_write_tokens,
            self.uncached_input_tokens,
        ) {
            (Some(read), Some(write), Some(uncached)) => {
                read.checked_add(write)?.checked_add(uncached)
            }
            _ => None,
        }
    }
}

/// Exactly one measurement basis is required: either provider-reported cache
/// reads/writes/uncached tokens (non-zero total) or a bounded input-token
/// estimate. Reported token fields stay `None` for an estimate and the hit
/// rate is computed only from reported values as
/// `floor(cache_read * 100 / (cache_read + cache_write + uncached_input))`.
pub fn measure_cache_usage(
    input: &CacheMeasurementInput,
) -> Result<CacheMeasurement, ContextError> {
    match (input.reported, input.estimated_input_tokens) {
        (Some(report), None) => {
            let total = report
                .cache_read_tokens
                .checked_add(report.cache_write_tokens)
                .and_then(|sum| sum.checked_add(report.uncached_input_tokens))
                .filter(|total| (1..=MAX_CACHE_TOKENS).contains(total))
                .ok_or(ContextError::Rule("context_cache_input"))?;
            let hit_rate = report
                .cache_read_tokens
                .checked_mul(100)
                .map(|value| value / total)
                .ok_or(ContextError::Rule("context_cache_input"))?;
            Ok(CacheMeasurement {
                label: CacheMeasurementLabel::ProviderReported,
                cache_read_tokens: Some(report.cache_read_tokens),
                cache_write_tokens: Some(report.cache_write_tokens),
                uncached_input_tokens: Some(report.uncached_input_tokens),
                estimated_input_tokens: None,
                cache_hit_rate_percent: Some(hit_rate),
            })
        }
        (None, Some(estimated)) => {
            if !(1..=MAX_CACHE_TOKENS).contains(&estimated) {
                return Err(ContextError::Rule("context_cache_input"));
            }
            Ok(CacheMeasurement {
                label: CacheMeasurementLabel::Estimated,
                cache_read_tokens: None,
                cache_write_tokens: None,
                uncached_input_tokens: None,
                estimated_input_tokens: Some(estimated),
                cache_hit_rate_percent: None,
            })
        }
        _ => Err(ContextError::Rule("context_cache_input")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(kind: ContextSectionKind, id: &str, content: &str) -> ContextSection {
        ContextSection {
            kind,
            section_id: id.to_string(),
            content: content.to_string(),
        }
    }

    fn digest(seed: char) -> String {
        std::iter::repeat_n(seed, 64).collect()
    }

    #[test]
    fn ordering_is_deterministic_and_stable_before_volatile() {
        let sections = vec![
            section(ContextSectionKind::ToolResult, "tool-1", "result body"),
            section(ContextSectionKind::TaskState, "task-1", "task body"),
            section(
                ContextSectionKind::ToolDefinition,
                "tool-def",
                "tool schema",
            ),
            section(ContextSectionKind::RecentConversation, "conv-1", "hello"),
            section(ContextSectionKind::ProjectRule, "rule-1", "rule body"),
            section(
                ContextSectionKind::Instructions,
                "instructions-1",
                "system body",
            ),
        ];
        let first = order_context_sections(&sections, true).expect("ordered");
        let mut permuted = sections.clone();
        permuted.reverse();
        let second = order_context_sections(&permuted, true).expect("ordered");
        assert_eq!(first, second);
        let kinds: Vec<ContextSectionKind> = first.order.iter().map(|entry| entry.kind).collect();
        assert_eq!(kinds, CONTEXT_SECTION_KINDS);
        assert_eq!(first.cache_control, CacheControlKind::ExplicitPrefix);
        let stable = &first.order[..2];
        assert!(stable.iter().all(|entry| entry.in_stable_prefix));
        assert!(first.order[2..].iter().all(|entry| !entry.in_stable_prefix));
        assert!(first.stable_prefix_bytes > 0);
        assert!(first.stable_prefix_bytes < first.serialized.len());
        assert!(
            first
                .serialized
                .starts_with("instructions|instructions-1|11\nsystem body\n")
        );
        let automatic = order_context_sections(&permuted, false).expect("ordered");
        assert_eq!(automatic.cache_control, CacheControlKind::AutomaticPrefix);
        assert_eq!(automatic.serialized, first.serialized);
    }

    #[test]
    fn ordering_rejects_invalid_sections() {
        let duplicate = vec![
            section(ContextSectionKind::Instructions, "same", "one"),
            section(ContextSectionKind::ToolDefinition, "same", "two"),
        ];
        assert_eq!(
            order_context_sections(&duplicate, true)
                .err()
                .map(|error| error.label()),
            Some("context_section_input")
        );
        let empty = vec![section(ContextSectionKind::Instructions, "one", "")];
        assert_eq!(
            order_context_sections(&empty, true)
                .err()
                .map(|error| error.label()),
            Some("context_section_input")
        );
        let oversized = vec![section(
            ContextSectionKind::Instructions,
            "one",
            &"x".repeat(MAX_CONTEXT_SECTION_BYTES + 1),
        )];
        assert_eq!(
            order_context_sections(&oversized, true)
                .err()
                .map(|error| error.label()),
            Some("context_section_input")
        );
        let nul = vec![section(
            ContextSectionKind::Instructions,
            "one",
            "bad\0body",
        )];
        assert_eq!(
            order_context_sections(&nul, true)
                .err()
                .map(|error| error.label()),
            Some("context_section_input")
        );
        let bad_id = vec![section(ContextSectionKind::Instructions, "bad id!", "body")];
        assert_eq!(
            order_context_sections(&bad_id, true)
                .err()
                .map(|error| error.label()),
            Some("context_section_input")
        );
    }

    #[test]
    fn cache_reuse_refuses_instruction_rule_and_permission_changes_first() {
        let base = CacheReuseInput {
            cached_prefix_sha256: digest('a'),
            current_prefix_sha256: digest('a'),
            cached_instructions_sha256: digest('b'),
            current_instructions_sha256: digest('b'),
            cached_rules_sha256: digest('c'),
            current_rules_sha256: digest('c'),
            cached_permissions_sha256: digest('d'),
            current_permissions_sha256: digest('d'),
        };
        assert_eq!(
            check_cache_reuse(&base).expect("decision").label,
            "cache_reuse_allowed"
        );
        let mut changed = base.clone();
        changed.current_permissions_sha256 = digest('e');
        changed.current_rules_sha256 = digest('e');
        changed.current_instructions_sha256 = digest('e');
        let decision = check_cache_reuse(&changed).expect("decision");
        assert!(!decision.reusable);
        assert_eq!(decision.label, "cache_instructions_changed");
        changed.current_instructions_sha256 = digest('b');
        let decision = check_cache_reuse(&changed).expect("decision");
        assert_eq!(decision.label, "cache_rules_changed");
        changed.current_rules_sha256 = digest('c');
        let decision = check_cache_reuse(&changed).expect("decision");
        assert_eq!(decision.label, "cache_permissions_changed");
        changed.current_permissions_sha256 = digest('d');
        changed.current_prefix_sha256 = digest('f');
        let decision = check_cache_reuse(&changed).expect("decision");
        assert_eq!(decision.label, "cache_prefix_changed");
        assert!(!decision.reusable);
        let mut invalid = base.clone();
        invalid.current_prefix_sha256 = "ABCDEF".to_string();
        assert_eq!(
            check_cache_reuse(&invalid).err().map(|error| error.label()),
            Some("context_cache_input")
        );
    }

    #[test]
    fn cache_measurement_labels_reported_and_estimated_without_inventing_values() {
        let reported = measure_cache_usage(&CacheMeasurementInput {
            reported: Some(ProviderCacheReport {
                cache_read_tokens: 60,
                cache_write_tokens: 20,
                uncached_input_tokens: 20,
            }),
            estimated_input_tokens: None,
        })
        .expect("reported");
        assert_eq!(reported.label, CacheMeasurementLabel::ProviderReported);
        assert_eq!(reported.cache_read_tokens, Some(60));
        assert_eq!(reported.cache_write_tokens, Some(20));
        assert_eq!(reported.uncached_input_tokens, Some(20));
        assert_eq!(reported.estimated_input_tokens, None);
        assert_eq!(reported.cache_hit_rate_percent, Some(60));
        assert_eq!(reported.provider_input_tokens(), Some(100));

        let estimated = measure_cache_usage(&CacheMeasurementInput {
            reported: None,
            estimated_input_tokens: Some(250),
        })
        .expect("estimated");
        assert_eq!(estimated.label, CacheMeasurementLabel::Estimated);
        assert_eq!(estimated.cache_read_tokens, None);
        assert_eq!(estimated.cache_write_tokens, None);
        assert_eq!(estimated.uncached_input_tokens, None);
        assert_eq!(estimated.estimated_input_tokens, Some(250));
        assert_eq!(estimated.cache_hit_rate_percent, None);
        assert_eq!(estimated.provider_input_tokens(), None);

        for invalid in [
            CacheMeasurementInput {
                reported: Some(ProviderCacheReport {
                    cache_read_tokens: 0,
                    cache_write_tokens: 0,
                    uncached_input_tokens: 0,
                }),
                estimated_input_tokens: None,
            },
            CacheMeasurementInput {
                reported: None,
                estimated_input_tokens: None,
            },
            CacheMeasurementInput {
                reported: Some(ProviderCacheReport {
                    cache_read_tokens: 1,
                    cache_write_tokens: 1,
                    uncached_input_tokens: 1,
                }),
                estimated_input_tokens: Some(3),
            },
            CacheMeasurementInput {
                reported: None,
                estimated_input_tokens: Some(0),
            },
            CacheMeasurementInput {
                reported: None,
                estimated_input_tokens: Some(MAX_CACHE_TOKENS + 1),
            },
        ] {
            assert_eq!(
                measure_cache_usage(&invalid)
                    .err()
                    .map(|error| error.label()),
                Some("context_cache_input")
            );
        }
    }

    #[test]
    fn ordering_and_measurement_boundaries_are_enforced() {
        let mut sections: Vec<ContextSection> = (0..MAX_CONTEXT_SECTIONS)
            .map(|index| {
                section(
                    ContextSectionKind::ToolResult,
                    &format!("s-{index:02}"),
                    "body",
                )
            })
            .collect();
        let ordered = order_context_sections(&sections, true).expect("max sections");
        assert_eq!(ordered.order.len(), MAX_CONTEXT_SECTIONS);
        assert_eq!(ordered.order[0].section_id, "s-00");
        assert_eq!(ordered.order[31].section_id, "s-31");
        sections.push(section(ContextSectionKind::ToolResult, "s-32", "body"));
        assert_eq!(
            order_context_sections(&sections, true)
                .err()
                .map(|error| error.label()),
            Some("context_section_input")
        );
        let max_id = "a".repeat(MAX_CONTEXT_SECTION_ID_CHARS);
        assert!(
            order_context_sections(
                &[section(ContextSectionKind::Instructions, &max_id, "body")],
                true
            )
            .is_ok()
        );
        let long_id = "a".repeat(MAX_CONTEXT_SECTION_ID_CHARS + 1);
        assert_eq!(
            order_context_sections(
                &[section(ContextSectionKind::Instructions, &long_id, "body")],
                true
            )
            .err()
            .map(|error| error.label()),
            Some("context_section_input")
        );
        assert!(
            order_context_sections(
                &[section(
                    ContextSectionKind::Instructions,
                    "tab-newline",
                    "line one\nline\ttwo"
                )],
                true
            )
            .is_ok()
        );
        assert_eq!(
            order_context_sections(
                &[section(
                    ContextSectionKind::Instructions,
                    "cr",
                    "line\rbreak"
                )],
                true
            )
            .err()
            .map(|error| error.label()),
            Some("context_section_input")
        );
        let tie = vec![
            section(ContextSectionKind::ToolResult, "b", "second"),
            section(ContextSectionKind::ToolResult, "a", "first"),
        ];
        let tie_ordered = order_context_sections(&tie, true).expect("tie order");
        assert_eq!(tie_ordered.order[0].section_id, "a");
        assert_eq!(tie_ordered.order[1].section_id, "b");

        let max_report = measure_cache_usage(&CacheMeasurementInput {
            reported: Some(ProviderCacheReport {
                cache_read_tokens: MAX_CACHE_TOKENS,
                cache_write_tokens: 0,
                uncached_input_tokens: 0,
            }),
            estimated_input_tokens: None,
        })
        .expect("max report");
        assert_eq!(max_report.cache_hit_rate_percent, Some(100));
        let max_estimate = measure_cache_usage(&CacheMeasurementInput {
            reported: None,
            estimated_input_tokens: Some(MAX_CACHE_TOKENS),
        })
        .expect("max estimate");
        assert_eq!(max_estimate.estimated_input_tokens, Some(MAX_CACHE_TOKENS));
        for invalid in [
            CacheMeasurementInput {
                reported: Some(ProviderCacheReport {
                    cache_read_tokens: MAX_CACHE_TOKENS + 1,
                    cache_write_tokens: 0,
                    uncached_input_tokens: 0,
                }),
                estimated_input_tokens: None,
            },
            CacheMeasurementInput {
                reported: Some(ProviderCacheReport {
                    cache_read_tokens: u64::MAX,
                    cache_write_tokens: 1,
                    uncached_input_tokens: 0,
                }),
                estimated_input_tokens: None,
            },
        ] {
            assert_eq!(
                measure_cache_usage(&invalid)
                    .err()
                    .map(|error| error.label()),
                Some("context_cache_input")
            );
        }
    }
}
