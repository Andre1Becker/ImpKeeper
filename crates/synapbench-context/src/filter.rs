//! Deterministic context filtering pipeline and filter registry (Round 6 Q77,
//! Q78). The registry declares every supported category with signatures,
//! recognized/preserved fields, size bounds, version, fallback, fixtures,
//! expected savings and failure cases. Filtering is a pure function of the
//! category, the input text and the byte bound; unknown formats are treated
//! conservatively and never rewritten or silently truncated.

use serde::{Deserialize, Serialize};

use crate::ContextError;

pub const MIN_FILTER_BYTES: usize = 256;
pub const DEFAULT_FILTER_BYTES: usize = 65_536;
pub const MAX_FILTER_BYTES: usize = 262_144;

const OMITTED_MARKER: &str = "[context-filter: omitted lines; retained artifact]";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterCategory {
    Git,
    Rust,
    JavaScript,
    Python,
    Builds,
    Containers,
    LinuxCommands,
    Logs,
    Search,
    StructuredData,
    Databases,
    Browser,
    Infrastructure,
    Mcp,
    Unknown,
}

impl FilterCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Git => "git",
            Self::Rust => "rust",
            Self::JavaScript => "javascript",
            Self::Python => "python",
            Self::Builds => "builds",
            Self::Containers => "containers",
            Self::LinuxCommands => "linux_commands",
            Self::Logs => "logs",
            Self::Search => "search",
            Self::StructuredData => "structured_data",
            Self::Databases => "databases",
            Self::Browser => "browser",
            Self::Infrastructure => "infrastructure",
            Self::Mcp => "mcp",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "git" => Self::Git,
            "rust" => Self::Rust,
            "javascript" => Self::JavaScript,
            "python" => Self::Python,
            "builds" => Self::Builds,
            "containers" => Self::Containers,
            "linux_commands" => Self::LinuxCommands,
            "logs" => Self::Logs,
            "search" => Self::Search,
            "structured_data" => Self::StructuredData,
            "databases" => Self::Databases,
            "browser" => Self::Browser,
            "infrastructure" => Self::Infrastructure,
            "mcp" => Self::Mcp,
            "unknown" => Self::Unknown,
            _ => return None,
        })
    }
}

/// Versioned descriptor of one registered deterministic filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FilterDescriptor {
    pub category: FilterCategory,
    pub filter_id: &'static str,
    pub version: u32,
    pub signatures: &'static [&'static str],
    pub recognized_fields: &'static [&'static str],
    pub preserved_fields: &'static [&'static str],
    pub max_bytes: usize,
    pub fallback: &'static str,
    pub fixtures: &'static [&'static str],
    pub savings_note: &'static str,
    pub failure_cases: &'static [&'static str],
}

const REGISTRY: [FilterDescriptor; 14] = [
    FilterDescriptor {
        category: FilterCategory::Git,
        filter_id: "git-diff-v1",
        version: 1,
        signatures: &["diff --git ", "On branch ", "@@ -", "commit "],
        recognized_fields: &["path", "hunk", "change_type"],
        preserved_fields: &["diff_hunk", "conflict_marker"],
        max_bytes: DEFAULT_FILTER_BYTES,
        fallback: "deterministic_line_filter",
        fixtures: &["fixtures/context/git-diff.log"],
        savings_note: "folds repeated identical context lines",
        failure_cases: &["binary_patch", "oversized_diagnostics"],
    },
    FilterDescriptor {
        category: FilterCategory::Rust,
        filter_id: "rustc-cargo-v1",
        version: 1,
        signatures: &["error[E", "Compiling ", "test result: ", "panicked at"],
        recognized_fields: &["diagnostic_code", "file", "line", "message"],
        preserved_fields: &["diagnostic_code", "file", "line", "message"],
        max_bytes: DEFAULT_FILTER_BYTES,
        fallback: "deterministic_line_filter",
        fixtures: &["fixtures/context/rust-build.log"],
        savings_note: "folds repeated build lines, keeps every diagnostic line exact",
        failure_cases: &["diagnostics_larger_than_bound"],
    },
    FilterDescriptor {
        category: FilterCategory::JavaScript,
        filter_id: "js-toolchain-v1",
        version: 1,
        signatures: &["error TS", "npm ERR!", "FAIL ", "PASS ", "node:"],
        recognized_fields: &["file", "line", "rule", "message"],
        preserved_fields: &["error_code", "file", "line", "message"],
        max_bytes: DEFAULT_FILTER_BYTES,
        fallback: "deterministic_line_filter",
        fixtures: &["fixtures/context/js-test.log"],
        savings_note: "folds repeated passing lines",
        failure_cases: &["diagnostics_larger_than_bound"],
    },
    FilterDescriptor {
        category: FilterCategory::Python,
        filter_id: "python-test-v1",
        version: 1,
        signatures: &[
            "Traceback (most recent call last)",
            "AssertionError",
            "pytest",
            "collected ",
        ],
        recognized_fields: &["file", "line", "test_id", "message"],
        preserved_fields: &["traceback_line", "assertion_line"],
        max_bytes: DEFAULT_FILTER_BYTES,
        fallback: "deterministic_line_filter",
        fixtures: &["fixtures/context/python-test.log"],
        savings_note: "folds repeated collection lines",
        failure_cases: &["traceback_larger_than_bound"],
    },
    FilterDescriptor {
        category: FilterCategory::Builds,
        filter_id: "build-output-v1",
        version: 1,
        signatures: &["Finished ", "make:", "CMake Error", "Building "],
        recognized_fields: &["target", "duration", "message"],
        preserved_fields: &["error_line", "warning_line"],
        max_bytes: DEFAULT_FILTER_BYTES,
        fallback: "deterministic_line_filter",
        fixtures: &["fixtures/context/build.log"],
        savings_note: "folds repeated progress lines",
        failure_cases: &["missing_target_reference"],
    },
    FilterDescriptor {
        category: FilterCategory::Containers,
        filter_id: "containers-v1",
        version: 1,
        signatures: &["docker ", "podman ", "Container ", "Step "],
        recognized_fields: &["container_id", "step", "exit_code"],
        preserved_fields: &["exit_code", "error_line"],
        max_bytes: DEFAULT_FILTER_BYTES,
        fallback: "deterministic_line_filter",
        fixtures: &["fixtures/context/container.log"],
        savings_note: "folds repeated layer steps",
        failure_cases: &["truncated_layer_log"],
    },
    FilterDescriptor {
        category: FilterCategory::LinuxCommands,
        filter_id: "linux-commands-v1",
        version: 1,
        signatures: &["systemctl", "chmod ", "journalctl", "#!/"],
        recognized_fields: &["command", "exit_code", "unit"],
        preserved_fields: &["error_line", "exit_code"],
        max_bytes: DEFAULT_FILTER_BYTES,
        fallback: "deterministic_line_filter",
        fixtures: &["fixtures/context/linux-command.log"],
        savings_note: "folds repeated status lines",
        failure_cases: &["interactive_output"],
    },
    FilterDescriptor {
        category: FilterCategory::Logs,
        filter_id: "logs-v1",
        version: 1,
        signatures: &["INFO ", "WARN ", "DEBUG ", "TRACE "],
        recognized_fields: &["level", "timestamp", "message"],
        preserved_fields: &["error_line", "warning_line", "failure_line"],
        max_bytes: DEFAULT_FILTER_BYTES,
        fallback: "deterministic_line_filter",
        fixtures: &["fixtures/context/long-log.log"],
        savings_note: "folds repeated identical lines, keeps every diagnostic line exact",
        failure_cases: &["diagnostics_larger_than_bound"],
    },
    FilterDescriptor {
        category: FilterCategory::Search,
        filter_id: "search-results-v1",
        version: 1,
        signatures: &["ripgrep", "grep ", ": match", " matches"],
        recognized_fields: &["path", "line", "match"],
        preserved_fields: &["match_line", "path"],
        max_bytes: DEFAULT_FILTER_BYTES,
        fallback: "deterministic_line_filter",
        fixtures: &["fixtures/context/search.log"],
        savings_note: "folds repeated identical match lines",
        failure_cases: &["binary_match"],
    },
    FilterDescriptor {
        category: FilterCategory::StructuredData,
        filter_id: "structured-data-v1",
        version: 1,
        signatures: &["{\"", "[{\"", "\"id\":"],
        recognized_fields: &["json_object", "json_array", "top_level_field"],
        preserved_fields: &["json_object", "top_level_field"],
        max_bytes: DEFAULT_FILTER_BYTES,
        fallback: "deterministic_line_filter",
        fixtures: &["fixtures/context/structure.json"],
        savings_note: "folds repeated identical lines of pretty-printed data",
        failure_cases: &["invalid_json", "oversized_diagnostics"],
    },
    FilterDescriptor {
        category: FilterCategory::Databases,
        filter_id: "databases-v1",
        version: 1,
        signatures: &["sqlite3", "SELECT ", "migration "],
        recognized_fields: &["statement", "row_count", "migration"],
        preserved_fields: &["error_line", "statement"],
        max_bytes: DEFAULT_FILTER_BYTES,
        fallback: "deterministic_line_filter",
        fixtures: &["fixtures/context/database.log"],
        savings_note: "folds repeated query output lines",
        failure_cases: &["truncated_result_set"],
    },
    FilterDescriptor {
        category: FilterCategory::Browser,
        filter_id: "browser-v1",
        version: 1,
        signatures: &["<!DOCTYPE html", "aria-", "role=", "page."],
        recognized_fields: &["node", "role", "selector"],
        preserved_fields: &["node", "role", "error_line"],
        max_bytes: DEFAULT_FILTER_BYTES,
        fallback: "deterministic_line_filter",
        fixtures: &["fixtures/context/browser.log"],
        savings_note: "folds repeated identical DOM lines",
        failure_cases: &["untrusted_page_content"],
    },
    FilterDescriptor {
        category: FilterCategory::Infrastructure,
        filter_id: "infrastructure-v1",
        version: 1,
        signatures: &["kubectl", "terraform", "helm ", "apiVersion:"],
        recognized_fields: &["resource", "namespace", "status"],
        preserved_fields: &["error_line", "status"],
        max_bytes: DEFAULT_FILTER_BYTES,
        fallback: "deterministic_line_filter",
        fixtures: &["fixtures/context/infrastructure.log"],
        savings_note: "folds repeated reconciliation lines",
        failure_cases: &["oversized_manifest"],
    },
    FilterDescriptor {
        category: FilterCategory::Mcp,
        filter_id: "mcp-v1",
        version: 1,
        signatures: &["jsonrpc", "tools/list", "initialize", "mcp"],
        recognized_fields: &["method", "id", "result"],
        preserved_fields: &["jsonrpc_error", "method"],
        max_bytes: DEFAULT_FILTER_BYTES,
        fallback: "deterministic_line_filter",
        fixtures: &["fixtures/context/mcp.log"],
        savings_note: "folds repeated list entries",
        failure_cases: &["untrusted_server_payload"],
    },
];

pub fn filter_registry() -> &'static [FilterDescriptor] {
    &REGISTRY
}

pub fn descriptor_for(category: FilterCategory) -> Option<&'static FilterDescriptor> {
    REGISTRY
        .iter()
        .find(|descriptor| descriptor.category == category)
}

/// Deterministic detection in registry order; anything unmatched is `Unknown`.
pub fn detect_category(input: &str) -> FilterCategory {
    REGISTRY
        .iter()
        .find(|descriptor| {
            descriptor
                .signatures
                .iter()
                .any(|signature| input.contains(signature))
        })
        .map(|descriptor| descriptor.category)
        .unwrap_or(FilterCategory::Unknown)
}

/// Exact diagnostic-line signatures preserved verbatim by filtering and used
/// by retained-artifact diagnostic retrieval.
pub fn is_diagnostic_line(line: &str) -> bool {
    [
        "error[",
        "error:",
        "error TS",
        "warning:",
        "warning[",
        "FAILED",
        "FAIL ",
        "panicked at",
        "Traceback (most recent call last)",
        "AssertionError",
        "Exception",
        "FATAL",
        "ERR!",
        "npm ERR!",
        "ERROR ",
        "WARN ",
        "fatal:",
        "Error:",
    ]
    .iter()
    .any(|signature| line.contains(signature))
}

pub fn diagnostic_lines(input: &str) -> Vec<&str> {
    input
        .split('\n')
        .filter(|line| is_diagnostic_line(line))
        .collect()
}

/// Coarse estimated token count used only for fixture-labelled estimates.
pub fn estimate_tokens(bytes: usize) -> u64 {
    (bytes as u64).div_ceil(4)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FilterReport {
    pub category: FilterCategory,
    pub filter_id: &'static str,
    pub filter_version: u32,
    pub input_bytes: usize,
    pub output_bytes: usize,
    pub input_lines: usize,
    pub output_lines: usize,
    pub diagnostics_preserved: usize,
    pub duplicates_folded: u64,
    pub omitted_lines: usize,
    pub truncated: bool,
    pub conservative: bool,
    pub fallback: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilteredText {
    pub text: String,
    pub report: FilterReport,
}

/// Applies the deterministic line filter for `category` within `max_bytes`.
///
/// Known formats fold runs of consecutive identical non-diagnostic lines and
/// preserve every diagnostic line exactly; when the result does not fit, all
/// diagnostic lines stay verbatim and non-diagnostic lines are omitted with a
/// fixed marker. If the diagnostic lines alone exceed the bound the call fails
/// closed with `context_filter_overflow` instead of truncating evidence.
/// Unknown formats pass through unchanged when they fit and fail closed when
/// they do not.
pub fn apply_filter(
    category: FilterCategory,
    input: &str,
    max_bytes: usize,
) -> Result<FilteredText, ContextError> {
    if !(MIN_FILTER_BYTES..=MAX_FILTER_BYTES).contains(&max_bytes) {
        return Err(ContextError::Rule("context_filter_bounds"));
    }
    let raw_lines: Vec<&str> = input.split('\n').collect();
    let diagnostics_total = raw_lines
        .iter()
        .filter(|line| is_diagnostic_line(line))
        .count();
    if category == FilterCategory::Unknown {
        if input.len() > max_bytes {
            return Err(ContextError::Rule("context_filter_overflow"));
        }
        let output_lines = raw_lines.len();
        return Ok(FilteredText {
            text: input.to_string(),
            report: FilterReport {
                category,
                filter_id: "unknown",
                filter_version: 1,
                input_bytes: input.len(),
                output_bytes: input.len(),
                input_lines: raw_lines.len(),
                output_lines,
                diagnostics_preserved: diagnostics_total,
                duplicates_folded: 0,
                omitted_lines: 0,
                truncated: false,
                conservative: true,
                fallback: "pass_through_conservative",
            },
        });
    }
    let descriptor =
        descriptor_for(category).ok_or(ContextError::Rule("context_filter_category"))?;
    struct Group {
        lines: Vec<String>,
        diagnostic: bool,
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut duplicates_folded: u64 = 0;
    let mut index = 0usize;
    while index < raw_lines.len() {
        let line = raw_lines[index];
        if is_diagnostic_line(line) {
            groups.push(Group {
                lines: vec![line.to_string()],
                diagnostic: true,
            });
            index += 1;
            continue;
        }
        let mut run = 1usize;
        if !line.is_empty() {
            while index + run < raw_lines.len()
                && raw_lines[index + run] == line
                && !is_diagnostic_line(raw_lines[index + run])
            {
                run += 1;
            }
        }
        let mut group_lines = vec![line.to_string()];
        if run > 1 {
            group_lines.push(format!("[context-filter: repeated {run} times]"));
            duplicates_folded += (run - 1) as u64;
        }
        groups.push(Group {
            lines: group_lines,
            diagnostic: false,
        });
        index += run;
    }
    let group_text = |group: &Group| group.lines.join("\n");
    let group_cost = |group: &Group| group_text(group).len() + 1;
    let folded = groups.iter().map(group_text).collect::<Vec<_>>().join("\n");
    if folded.len() <= max_bytes {
        let output_lines = groups.iter().map(|group| group.lines.len()).sum();
        return Ok(FilteredText {
            text: folded.clone(),
            report: FilterReport {
                category,
                filter_id: descriptor.filter_id,
                filter_version: descriptor.version,
                input_bytes: input.len(),
                output_bytes: folded.len(),
                input_lines: raw_lines.len(),
                output_lines,
                diagnostics_preserved: diagnostics_total,
                duplicates_folded,
                omitted_lines: 0,
                truncated: false,
                conservative: false,
                fallback: descriptor.fallback,
            },
        });
    }
    let diagnostic_cost: usize = groups
        .iter()
        .filter(|group| group.diagnostic)
        .map(&group_cost)
        .sum();
    if diagnostic_cost + OMITTED_MARKER.len() > max_bytes {
        return Err(ContextError::Rule("context_filter_overflow"));
    }
    let mut budget = max_bytes - diagnostic_cost - OMITTED_MARKER.len();
    let mut keep = vec![false; groups.len()];
    let mut omitted_lines = 0usize;
    for (position, group) in groups.iter().enumerate() {
        if group.diagnostic {
            keep[position] = true;
            continue;
        }
        let cost = group_cost(group);
        if cost <= budget {
            keep[position] = true;
            budget -= cost;
        } else {
            omitted_lines += group.lines.len();
        }
    }
    let mut output_lines: Vec<&str> = Vec::new();
    let mut marker_written = false;
    for (position, group) in groups.iter().enumerate() {
        if keep[position] {
            for line in &group.lines {
                output_lines.push(line.as_str());
            }
        } else if !marker_written {
            output_lines.push(OMITTED_MARKER);
            marker_written = true;
        }
    }
    if !marker_written {
        output_lines.push(OMITTED_MARKER);
    }
    let output = output_lines.join("\n");
    if output.len() > max_bytes {
        return Err(ContextError::Rule("context_filter_overflow"));
    }
    let output_count = output_lines.len();
    // `output` borrows from `output_lines`; build the report before returning.
    let report = FilterReport {
        category,
        filter_id: descriptor.filter_id,
        filter_version: descriptor.version,
        input_bytes: input.len(),
        output_bytes: output.len(),
        input_lines: raw_lines.len(),
        output_lines: output_count,
        diagnostics_preserved: diagnostics_total,
        duplicates_folded,
        omitted_lines,
        truncated: true,
        conservative: false,
        fallback: descriptor.fallback,
    };
    Ok(FilteredText {
        text: output,
        report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_covers_every_required_category_with_complete_metadata() {
        let categories = [
            FilterCategory::Git,
            FilterCategory::Rust,
            FilterCategory::JavaScript,
            FilterCategory::Python,
            FilterCategory::Builds,
            FilterCategory::Containers,
            FilterCategory::LinuxCommands,
            FilterCategory::Logs,
            FilterCategory::Search,
            FilterCategory::StructuredData,
            FilterCategory::Databases,
            FilterCategory::Browser,
            FilterCategory::Infrastructure,
            FilterCategory::Mcp,
        ];
        assert_eq!(filter_registry().len(), categories.len());
        for category in categories {
            let descriptor = descriptor_for(category).expect("registered category");
            assert_eq!(descriptor.category, category);
            assert!(!descriptor.filter_id.is_empty());
            assert!(descriptor.version >= 1);
            assert!(!descriptor.signatures.is_empty());
            assert!(!descriptor.recognized_fields.is_empty());
            assert!(!descriptor.preserved_fields.is_empty());
            assert!(descriptor.max_bytes >= MIN_FILTER_BYTES);
            assert!(!descriptor.fallback.is_empty());
            assert!(!descriptor.fixtures.is_empty());
            assert!(!descriptor.savings_note.is_empty());
            assert!(!descriptor.failure_cases.is_empty());
            assert_eq!(FilterCategory::parse(category.as_str()), Some(category));
        }
        assert!(descriptor_for(FilterCategory::Unknown).is_none());
    }

    #[test]
    fn detection_matches_each_category_fixture() {
        let samples = [
            ("diff --git a/x b/x", FilterCategory::Git),
            ("error[E0425]: cannot find value", FilterCategory::Rust),
            ("npm ERR! test failed", FilterCategory::JavaScript),
            ("Traceback (most recent call last)", FilterCategory::Python),
            ("make: *** [all] Error 2", FilterCategory::Builds),
            ("docker run fixture", FilterCategory::Containers),
            ("journalctl -u fixture", FilterCategory::LinuxCommands),
            ("INFO step start", FilterCategory::Logs),
            ("ripgrep result", FilterCategory::Search),
            ("{\"id\": 1}", FilterCategory::StructuredData),
            ("sqlite3 fixture.sqlite", FilterCategory::Databases),
            ("<!DOCTYPE html><html>", FilterCategory::Browser),
            ("kubectl get pods", FilterCategory::Infrastructure),
            ("jsonrpc tools/list", FilterCategory::Mcp),
            ("plain unstructured text", FilterCategory::Unknown),
        ];
        for (sample, expected) in samples {
            assert_eq!(detect_category(sample), expected, "{sample}");
        }
    }

    #[test]
    fn late_failure_and_warning_inside_long_log_stay_exact() {
        let mut log = String::new();
        log.push_str("INFO build start\n");
        for _ in 0..80 {
            log.push_str("INFO compiling module\n");
        }
        log.push_str("WARN deprecated fixture flag\n");
        log.push_str("INFO compiling module\n");
        for index in 0..40 {
            log.push_str(&format!(
                "INFO unique diagnostic context line number {index:02}\n"
            ));
        }
        log.push_str("error: assertion failed at src/lib.rs:42:9\n");
        log.push_str("FAILED fixture_test\n");
        let filtered = apply_filter(FilterCategory::Logs, &log, 512).expect("filtered");
        assert!(filtered.report.truncated);
        assert!(filtered.report.duplicates_folded >= 79);
        assert!(filtered.text.contains("[context-filter: repeated"));
        assert!(
            filtered
                .text
                .contains("[context-filter: omitted lines; retained artifact]")
        );
        assert_eq!(
            filtered
                .text
                .lines()
                .filter(|l| *l == "WARN deprecated fixture flag")
                .count(),
            1
        );
        assert_eq!(
            filtered
                .text
                .lines()
                .filter(|l| *l == "error: assertion failed at src/lib.rs:42:9")
                .count(),
            1
        );
        assert_eq!(filtered.report.diagnostics_preserved, 3);
        assert!(filtered.text.len() <= 512);
    }

    #[test]
    fn oversized_diagnostics_fail_closed_without_truncation() {
        let mut log = String::new();
        for index in 0..40 {
            log.push_str(&format!("error: diagnostic line {index} with padding\n"));
        }
        let error = apply_filter(FilterCategory::Logs, &log, 256).expect_err("must fail closed");
        assert_eq!(error.label(), "context_filter_overflow");
    }

    #[test]
    fn unknown_formats_are_conservative_and_never_rewritten() {
        let input = "plain fixture text\nplain fixture text\n";
        let filtered = apply_filter(FilterCategory::Unknown, input, 1024).expect("fits");
        assert_eq!(filtered.text, input);
        assert!(filtered.report.conservative);
        assert_eq!(filtered.report.duplicates_folded, 0);
        let big = "x".repeat(MIN_FILTER_BYTES + 1);
        let error = apply_filter(FilterCategory::Unknown, &big, MIN_FILTER_BYTES)
            .expect_err("must fail closed");
        assert_eq!(error.label(), "context_filter_overflow");
    }

    #[test]
    fn filter_bounds_cover_both_upper_and_lower_limits() {
        let upper =
            apply_filter(FilterCategory::Logs, "INFO x", MAX_FILTER_BYTES + 1).expect_err("upper");
        assert_eq!(upper.label(), "context_filter_bounds");
        let lower =
            apply_filter(FilterCategory::Logs, "INFO x", MIN_FILTER_BYTES - 1).expect_err("lower");
        assert_eq!(lower.label(), "context_filter_bounds");
    }

    #[test]
    fn diagnostic_duplicates_are_never_folded_and_exact_boundary_fits() {
        let duplicate = apply_filter(FilterCategory::Logs, "error: x\nerror: x\n", 512)
            .expect("diagnostics preserved");
        assert_eq!(duplicate.report.diagnostics_preserved, 2);
        assert_eq!(duplicate.report.duplicates_folded, 0);
        assert_eq!(duplicate.text, "error: x\nerror: x\n");
        let diagnostic = format!("error: {}", "a".repeat(215));
        let input = format!("{diagnostic}\n{}", "y".repeat(500));
        let marker = "[context-filter: omitted lines; retained artifact]";
        let exact = diagnostic.len() + 1 + marker.len();
        let filtered = apply_filter(FilterCategory::Logs, &input, exact).expect("exact fit");
        assert!(filtered.report.truncated);
        assert_eq!(filtered.text.len(), exact);
        assert_eq!(filtered.text, format!("{diagnostic}\n{marker}"));
    }

    #[test]
    fn registry_descriptor_fields_are_exact_and_fixture_files_exist() {
        for descriptor in filter_registry() {
            assert_eq!(descriptor.version, 1);
            assert_eq!(descriptor.max_bytes, DEFAULT_FILTER_BYTES);
            assert_eq!(descriptor.fallback, "deterministic_line_filter");
            for fixture in descriptor.fixtures {
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../..")
                    .join(fixture);
                assert!(path.exists(), "missing fixture {fixture}");
            }
        }
    }

    #[test]
    fn filter_bounds_and_empty_input_are_deterministic() {
        let error = apply_filter(FilterCategory::Logs, "INFO x", MIN_FILTER_BYTES - 1)
            .expect_err("out of bounds");
        assert_eq!(error.label(), "context_filter_bounds");
        let filtered = apply_filter(FilterCategory::Logs, "", 512).expect("empty ok");
        assert_eq!(filtered.text, "");
        assert_eq!(filtered.report.input_lines, 1);
        assert_eq!(estimate_tokens(0), 0);
        assert_eq!(estimate_tokens(1), 1);
        assert_eq!(estimate_tokens(7), 2);
    }
}
