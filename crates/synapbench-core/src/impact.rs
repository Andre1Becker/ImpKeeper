//! Per-task impact budget contract (Round 22 Q279): bounded, validated impact
//! declarations, budgets and pure prospective-count evaluation. A bound of
//! zero means no change is allowed; there is no unlimited option.

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default maximum number of distinct changed files for one task.
pub const DEFAULT_MAX_CHANGED_FILES: u32 = 20;
/// Default maximum number of external effects for one task.
pub const DEFAULT_MAX_EXTERNAL_EFFECTS: u32 = 10;
/// Default maximum number of distinct canonical targets for one task.
pub const DEFAULT_MAX_DISTINCT_TARGETS: u32 = 5;
/// Inclusive upper bound of any configured budget bound (`bound <= 10_000`).
pub const MAX_IMPACT_BOUND: u32 = 10_000;
/// Maximum values in one `changed_files` or `targets` declaration list.
pub const MAX_IMPACT_DECLARATION_VALUES: usize = 64;
/// Maximum characters of one canonical changed-file or target value.
pub const MAX_IMPACT_VALUE_CHARS: usize = 512;
/// Maximum characters of one action id.
pub const MAX_IMPACT_ACTION_ID_CHARS: usize = 128;

/// Fixed fail-closed validation error carrying a stable label.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("impact budget rule violation: {0}")]
pub struct ImpactError(pub &'static str);

impl ImpactError {
    pub fn label(&self) -> &'static str {
        self.0
    }
}

/// Validated per-task impact budget with three non-negative bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImpactBudget {
    pub max_changed_files: u32,
    pub max_external_effects: u32,
    pub max_distinct_targets: u32,
}

impl Default for ImpactBudget {
    fn default() -> Self {
        Self::defaults()
    }
}

impl ImpactBudget {
    /// The initial configurable defaults as named constants.
    pub const fn defaults() -> Self {
        Self {
            max_changed_files: DEFAULT_MAX_CHANGED_FILES,
            max_external_effects: DEFAULT_MAX_EXTERNAL_EFFECTS,
            max_distinct_targets: DEFAULT_MAX_DISTINCT_TARGETS,
        }
    }

    pub fn bound(&self, bound: ImpactBound) -> u32 {
        match bound {
            ImpactBound::ChangedFiles => self.max_changed_files,
            ImpactBound::ExternalEffects => self.max_external_effects,
            ImpactBound::DistinctTargets => self.max_distinct_targets,
        }
    }

    /// Each bound must not exceed [`MAX_IMPACT_BOUND`]; zero is valid and
    /// means no change is allowed.
    pub fn validate(&self) -> Result<(), ImpactError> {
        if self.max_changed_files > MAX_IMPACT_BOUND {
            return Err(ImpactError("impact_budget_changed_files"));
        }
        if self.max_external_effects > MAX_IMPACT_BOUND {
            return Err(ImpactError("impact_budget_external_effects"));
        }
        if self.max_distinct_targets > MAX_IMPACT_BOUND {
            return Err(ImpactError("impact_budget_distinct_targets"));
        }
        Ok(())
    }
}

/// One of the three bounded impact dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpactBound {
    ChangedFiles,
    ExternalEffects,
    DistinctTargets,
}

impl ImpactBound {
    pub const ALL: [ImpactBound; 3] = [
        ImpactBound::ChangedFiles,
        ImpactBound::ExternalEffects,
        ImpactBound::DistinctTargets,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ChangedFiles => "changed_files",
            Self::ExternalEffects => "external_effects",
            Self::DistinctTargets => "distinct_targets",
        }
    }
}

impl fmt::Display for ImpactBound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Kind of a canonical impact value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImpactValueKind {
    ChangedFile,
    Target,
}

/// A guarded action's declared prospective impact before dispatch.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImpactDeclaration {
    #[serde(default)]
    pub changed_files: Vec<String>,
    #[serde(default)]
    pub external_effect: bool,
    /// Canonical identity of the declared external effect (the journal
    /// idempotency key of the guarded effect). When absent the action id is
    /// the declared effect identity; when the effect is declared the same key
    /// in the durable journal never counts twice.
    #[serde(default)]
    pub external_effect_key: Option<String>,
    #[serde(default)]
    pub targets: Vec<String>,
}

impl ImpactDeclaration {
    /// Sorted, de-duplicated canonical form used for counting and approval
    /// scope binding.
    pub fn canonical(&self) -> Self {
        let mut changed_files = self.changed_files.clone();
        changed_files.sort();
        changed_files.dedup();
        let mut targets = self.targets.clone();
        targets.sort();
        targets.dedup();
        Self {
            changed_files,
            external_effect: self.external_effect,
            external_effect_key: self.external_effect_key.clone(),
            targets,
        }
    }

    /// Validates list bounds and every value grammar before any write.
    pub fn validate(&self) -> Result<(), ImpactError> {
        if self.changed_files.len() > MAX_IMPACT_DECLARATION_VALUES {
            return Err(ImpactError("impact_declaration_changed_files"));
        }
        if self.targets.len() > MAX_IMPACT_DECLARATION_VALUES {
            return Err(ImpactError("impact_declaration_targets"));
        }
        match (&self.external_effect_key, self.external_effect) {
            (Some(key), true) => {
                if !is_valid_impact_value(key, ImpactValueKind::Target) {
                    return Err(ImpactError("impact_declaration_effect_key"));
                }
            }
            (Some(_), false) => return Err(ImpactError("impact_declaration_effect_key")),
            (None, _) => {}
        }
        for value in &self.changed_files {
            if !is_valid_impact_value(value, ImpactValueKind::ChangedFile) {
                return Err(ImpactError("impact_declaration_value"));
            }
        }
        for value in &self.targets {
            if !is_valid_impact_value(value, ImpactValueKind::Target) {
                return Err(ImpactError("impact_declaration_value"));
            }
        }
        Ok(())
    }
}

/// Counts of one task's durable confirmed or prospective impact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ImpactCounts {
    pub changed_files: u32,
    pub external_effects: u32,
    pub distinct_targets: u32,
}

impl ImpactCounts {
    pub fn count(&self, bound: ImpactBound) -> u32 {
        match bound {
            ImpactBound::ChangedFiles => self.changed_files,
            ImpactBound::ExternalEffects => self.external_effects,
            ImpactBound::DistinctTargets => self.distinct_targets,
        }
    }
}

/// Evaluation of one prospective action against the task's budget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpactEvaluation {
    pub budget: ImpactBudget,
    pub confirmed: ImpactCounts,
    pub prospective: ImpactCounts,
    pub exceeded: Vec<ImpactBound>,
}

impl ImpactEvaluation {
    pub fn within_budget(&self) -> bool {
        self.exceeded.is_empty()
    }

    pub fn exceeded_labels(&self) -> Vec<&'static str> {
        self.exceeded.iter().map(|bound| bound.label()).collect()
    }
}

/// Valid canonical action id: 1-128 ASCII characters from `[A-Za-z0-9_.:-]`.
pub fn is_valid_action_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_IMPACT_ACTION_ID_CHARS
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

fn value_charset_ok(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_IMPACT_VALUE_CHARS
        && !value.chars().any(char::is_control)
        && value.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'/' | b'@' | b'+' | b'-')
        })
}

/// Canonical changed-file or target value grammar. Changed files are relative
/// project paths with no leading `/`, no empty segment and no `.`/`..`
/// segment; targets are bounded canonical identifiers from the same character
/// set and are never `.` or `..`.
pub fn is_valid_impact_value(value: &str, kind: ImpactValueKind) -> bool {
    if !value_charset_ok(value) || value == "." || value == ".." {
        return false;
    }
    match kind {
        ImpactValueKind::Target => true,
        ImpactValueKind::ChangedFile => {
            if value.starts_with('/') || value.ends_with('/') {
                return false;
            }
            value
                .split('/')
                .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
        }
    }
}

/// Bounds exceeded by already-confirmed counts.
pub fn impact_exceeded(budget: &ImpactBudget, counts: &ImpactCounts) -> Vec<ImpactBound> {
    ImpactBound::ALL
        .into_iter()
        .filter(|bound| counts.count(*bound) > budget.bound(*bound))
        .collect()
}

fn bounded_len(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

/// Pure prospective evaluation over the task's durable confirmed file,
/// external-effect identity and target sets. A declared external effect whose
/// canonical identity is already confirmed does not count twice.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_impact_sets(
    budget: &ImpactBudget,
    declaration: &ImpactDeclaration,
    confirmed_changed_files: &[String],
    confirmed_external_effects: &[String],
    confirmed_targets: &[String],
) -> Result<ImpactEvaluation, ImpactError> {
    budget.validate()?;
    declaration.validate()?;
    let canonical = declaration.canonical();
    let confirmed_files: std::collections::BTreeSet<&str> =
        confirmed_changed_files.iter().map(String::as_str).collect();
    let confirmed_effects: std::collections::BTreeSet<&str> = confirmed_external_effects
        .iter()
        .map(String::as_str)
        .collect();
    let confirmed_targets: std::collections::BTreeSet<&str> =
        confirmed_targets.iter().map(String::as_str).collect();
    let prospective_files: std::collections::BTreeSet<&str> = confirmed_files
        .iter()
        .copied()
        .chain(canonical.changed_files.iter().map(String::as_str))
        .collect();
    let prospective_targets: std::collections::BTreeSet<&str> = confirmed_targets
        .iter()
        .copied()
        .chain(canonical.targets.iter().map(String::as_str))
        .collect();
    let prospective_external_effects = if canonical.external_effect
        && !canonical
            .external_effect_key
            .as_deref()
            .is_some_and(|key| confirmed_effects.contains(key))
    {
        bounded_len(confirmed_effects.len()).saturating_add(1)
    } else {
        bounded_len(confirmed_effects.len())
    };
    let confirmed = ImpactCounts {
        changed_files: bounded_len(confirmed_files.len()),
        external_effects: bounded_len(confirmed_effects.len()),
        distinct_targets: bounded_len(confirmed_targets.len()),
    };
    let prospective = ImpactCounts {
        changed_files: bounded_len(prospective_files.len()),
        external_effects: prospective_external_effects,
        distinct_targets: bounded_len(prospective_targets.len()),
    };
    let exceeded = impact_exceeded(budget, &prospective);
    Ok(ImpactEvaluation {
        budget: *budget,
        confirmed,
        prospective,
        exceeded,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decl(
        files: &[&str],
        effect: bool,
        key: Option<&str>,
        targets: &[&str],
    ) -> ImpactDeclaration {
        ImpactDeclaration {
            changed_files: files.iter().map(|value| (*value).to_string()).collect(),
            external_effect: effect,
            external_effect_key: key.map(str::to_string),
            targets: targets.iter().map(|value| (*value).to_string()).collect(),
        }
    }

    #[test]
    fn defaults_are_named_constants_and_validate() {
        let budget = ImpactBudget::defaults();
        assert_eq!(budget, ImpactBudget::default());
        assert_eq!(budget.max_changed_files, DEFAULT_MAX_CHANGED_FILES);
        assert_eq!(budget.max_external_effects, DEFAULT_MAX_EXTERNAL_EFFECTS);
        assert_eq!(budget.max_distinct_targets, DEFAULT_MAX_DISTINCT_TARGETS);
        assert_eq!(budget.validate(), Ok(()));
        assert_eq!(budget.bound(ImpactBound::ChangedFiles), 20);
        assert_eq!(budget.bound(ImpactBound::ExternalEffects), 10);
        assert_eq!(budget.bound(ImpactBound::DistinctTargets), 5);
    }

    #[test]
    fn zero_bounds_are_valid_and_mean_no_change_allowed() {
        let zero = ImpactBudget {
            max_changed_files: 0,
            max_external_effects: 0,
            max_distinct_targets: 0,
        };
        assert_eq!(zero.validate(), Ok(()));
        let empty = ImpactDeclaration::default();
        let within = evaluate_impact_sets(&zero, &empty, &[], &[], &[]).expect("pure evaluation");
        assert!(within.within_budget());
        let file = decl(&["src/lib.rs"], false, None, &[]);
        let over = evaluate_impact_sets(&zero, &file, &[], &[], &[]).expect("pure evaluation");
        assert!(!over.within_budget());
        assert_eq!(over.exceeded, vec![ImpactBound::ChangedFiles]);
        assert_eq!(over.exceeded_labels(), vec!["changed_files"]);
    }

    #[test]
    fn bound_validation_accepts_max_and_rejects_every_overflow_label() {
        let at_max = ImpactBudget {
            max_changed_files: MAX_IMPACT_BOUND,
            max_external_effects: MAX_IMPACT_BOUND,
            max_distinct_targets: MAX_IMPACT_BOUND,
        };
        assert_eq!(at_max.validate(), Ok(()));
        for (budget, label) in [
            (
                ImpactBudget {
                    max_changed_files: MAX_IMPACT_BOUND + 1,
                    ..at_max
                },
                "impact_budget_changed_files",
            ),
            (
                ImpactBudget {
                    max_external_effects: MAX_IMPACT_BOUND + 1,
                    ..at_max
                },
                "impact_budget_external_effects",
            ),
            (
                ImpactBudget {
                    max_distinct_targets: MAX_IMPACT_BOUND + 1,
                    ..at_max
                },
                "impact_budget_distinct_targets",
            ),
        ] {
            assert_eq!(budget.validate().unwrap_err().label(), label);
        }
    }

    #[test]
    fn budget_deserialization_rejects_negative_overflow_wrong_type_and_extra_fields() {
        assert!(
            serde_json::from_str::<ImpactBudget>(
                r#"{"max_changed_files":-1,"max_external_effects":1,"max_distinct_targets":1}"#
            )
            .is_err()
        );
        assert!(serde_json::from_str::<ImpactBudget>(
            r#"{"max_changed_files":4294967296,"max_external_effects":1,"max_distinct_targets":1}"#
        )
        .is_err());
        assert!(
            serde_json::from_str::<ImpactBudget>(
                r#"{"max_changed_files":"5","max_external_effects":1,"max_distinct_targets":1}"#
            )
            .is_err()
        );
        assert!(serde_json::from_str::<ImpactBudget>(
            r#"{"max_changed_files":1,"max_external_effects":1,"max_distinct_targets":1,"unlimited":true}"#
        )
        .is_err());
        assert!(
            serde_json::from_str::<ImpactBudget>(
                r#"{"max_changed_files":0,"max_external_effects":0,"max_distinct_targets":0}"#
            )
            .is_ok()
        );
    }

    #[test]
    fn declaration_value_grammar_is_fixed() {
        let ok = decl(
            &["src/lib.rs", "docs/adr/0151.md"],
            true,
            Some("idem-effect-1"),
            &["project-a:reports/test-report.json"],
        );
        assert_eq!(ok.validate(), Ok(()));
        for value in [
            "",
            "/abs/path",
            "src//lib.rs",
            "src/./lib.rs",
            "src/../lib.rs",
            "src/",
            ".",
            "..",
            "a b",
            "a\\b",
            "tab\tfile",
        ] {
            let bad = decl(&[value], false, None, &[]);
            assert_eq!(
                bad.validate().unwrap_err().label(),
                "impact_declaration_value",
                "value {value:?} must be rejected"
            );
        }
        let long = "a".repeat(MAX_IMPACT_VALUE_CHARS + 1);
        let too_long = decl(&[&long], false, None, &[]);
        assert_eq!(
            too_long.validate().unwrap_err().label(),
            "impact_declaration_value"
        );
    }

    #[test]
    fn external_effect_key_is_validated_and_bound_to_the_declaration() {
        // A key on an undeclared effect fails closed.
        let key_without_effect = decl(&[], false, Some("idem-effect-1"), &[]);
        assert_eq!(
            key_without_effect.validate().unwrap_err().label(),
            "impact_declaration_effect_key"
        );
        for bad_key in ["", "bad key", "a,b", ".", ".."] {
            let bad = decl(&[], true, Some(bad_key), &[]);
            assert_eq!(
                bad.validate().unwrap_err().label(),
                "impact_declaration_effect_key",
                "key {bad_key:?} must be rejected"
            );
        }
        // An absent key is valid and means the action id is the identity.
        assert_eq!(decl(&[], true, None, &[]).validate(), Ok(()));
        // A confirmed identity is never counted twice.
        let budget = ImpactBudget {
            max_changed_files: 5,
            max_external_effects: 1,
            max_distinct_targets: 5,
        };
        let confirmed_effects = vec!["idem-effect-1".to_string()];
        let same = decl(&[], true, Some("idem-effect-1"), &[]);
        let evaluation =
            evaluate_impact_sets(&budget, &same, &[], &confirmed_effects, &[]).expect("evaluate");
        assert_eq!(evaluation.confirmed.external_effects, 1);
        assert_eq!(evaluation.prospective.external_effects, 1);
        assert!(evaluation.within_budget());
        let other = decl(&[], true, Some("idem-effect-2"), &[]);
        let evaluation =
            evaluate_impact_sets(&budget, &other, &[], &confirmed_effects, &[]).expect("evaluate");
        assert_eq!(evaluation.prospective.external_effects, 2);
        assert_eq!(evaluation.exceeded, vec![ImpactBound::ExternalEffects]);
    }

    #[test]
    fn declaration_list_bounds_fail_closed() {
        let many: Vec<String> = (0..=MAX_IMPACT_DECLARATION_VALUES)
            .map(|index| format!("file-{index}.txt"))
            .collect();
        let files = ImpactDeclaration {
            changed_files: many.clone(),
            external_effect: false,
            external_effect_key: None,
            targets: vec![],
        };
        assert_eq!(
            files.validate().unwrap_err().label(),
            "impact_declaration_changed_files"
        );
        let targets = ImpactDeclaration {
            changed_files: vec![],
            external_effect: false,
            external_effect_key: None,
            targets: many,
        };
        assert_eq!(
            targets.validate().unwrap_err().label(),
            "impact_declaration_targets"
        );
    }

    #[test]
    fn action_id_grammar_is_fixed() {
        assert!(is_valid_action_id("action-1:write_file"));
        assert!(is_valid_action_id("a"));
        assert!(!is_valid_action_id(""));
        assert!(!is_valid_action_id("action 1"));
        assert!(!is_valid_action_id("action/1"));
        assert!(!is_valid_action_id(
            &"a".repeat(MAX_IMPACT_ACTION_ID_CHARS + 1)
        ));
    }

    #[test]
    fn prospective_counts_dedupe_against_confirmed_sets_and_each_bound() {
        let budget = ImpactBudget {
            max_changed_files: 2,
            max_external_effects: 1,
            max_distinct_targets: 1,
        };
        let confirmed_files = vec!["src/a.rs".to_string(), "src/b.rs".to_string()];
        let confirmed_effects = vec!["idem-effect-1".to_string()];
        let confirmed_targets = vec!["target-a".to_string()];
        let declaration = ImpactDeclaration {
            changed_files: vec!["src/b.rs".into(), "src/c.rs".into(), "src/c.rs".into()],
            external_effect: true,
            external_effect_key: Some("idem-effect-2".into()),
            targets: vec!["target-a".into(), "target-b".into()],
        };
        let evaluation = evaluate_impact_sets(
            &budget,
            &declaration,
            &confirmed_files,
            &confirmed_effects,
            &confirmed_targets,
        )
        .expect("evaluate");
        assert_eq!(
            evaluation.confirmed,
            ImpactCounts {
                changed_files: 2,
                external_effects: 1,
                distinct_targets: 1
            }
        );
        assert_eq!(
            evaluation.prospective,
            ImpactCounts {
                changed_files: 3,
                external_effects: 2,
                distinct_targets: 2
            }
        );
        assert_eq!(
            evaluation.exceeded,
            vec![
                ImpactBound::ChangedFiles,
                ImpactBound::ExternalEffects,
                ImpactBound::DistinctTargets
            ]
        );
        // Canonical ordering is stable regardless of input order.
        let reordered = ImpactDeclaration {
            changed_files: vec!["src/c.rs".into(), "src/b.rs".into(), "src/c.rs".into()],
            ..declaration
        };
        assert_eq!(
            reordered.canonical().changed_files,
            vec!["src/b.rs", "src/c.rs"]
        );
        let again = evaluate_impact_sets(
            &budget,
            &reordered,
            &confirmed_files,
            &confirmed_effects,
            &confirmed_targets,
        )
        .expect("evaluate");
        assert_eq!(again, evaluation);
    }

    #[test]
    fn exactly_at_bound_is_within_and_one_over_exceeds() {
        let budget = ImpactBudget {
            max_changed_files: 1,
            max_external_effects: 1,
            max_distinct_targets: 1,
        };
        let at_bound = decl(&["src/a.rs"], true, None, &["target-a"]);
        let evaluation = evaluate_impact_sets(&budget, &at_bound, &[], &[], &[]).expect("evaluate");
        assert!(evaluation.within_budget());
        let over = decl(
            &["src/a.rs", "src/b.rs"],
            true,
            None,
            &["target-a", "target-b"],
        );
        let evaluation = evaluate_impact_sets(&budget, &over, &[], &[], &[]).expect("evaluate");
        assert_eq!(
            evaluation.exceeded,
            vec![ImpactBound::ChangedFiles, ImpactBound::DistinctTargets]
        );
    }
}
