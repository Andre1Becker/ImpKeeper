//! WP08 project-scoped deterministic index: source snapshots, default
//! exclusions, symbol/import extraction, citations and incremental
//! invalidation. Pure and fixture-only.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::KnowledgeError;
use crate::model::{
    has_no_control, has_no_control_or_whitespace, is_knowledge_token, validate_source_path,
};

pub const MAX_INDEX_FILES: usize = 512;
pub const MAX_INDEX_FILE_BYTES: usize = 65_536;
pub const MAX_INDEX_TOTAL_BYTES: usize = 1_048_576;
pub const MAX_INDEX_PATH_CHARS: usize = 256;
pub const MAX_INDEX_IMPORTS: usize = 64;
pub const MAX_INDEX_SIGNATURE_CHARS: usize = 200;
pub const MAX_INDEX_DIAGNOSTICS: usize = 16;
pub const MAX_INDEX_EXCLUSIONS: usize = 512;
pub const MAX_SYMBOLS_PER_FILE: usize = 256;
pub const INDEX_ENTRY_KIND_ORDER: [IndexEntryKind; 2] =
    [IndexEntryKind::File, IndexEntryKind::Symbol];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexEntryKind {
    File,
    Symbol,
}

impl IndexEntryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Symbol => "symbol",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        INDEX_ENTRY_KIND_ORDER
            .into_iter()
            .find(|kind| kind.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExclusionReason {
    Generated,
    Dependency,
    Cache,
    Sensitive,
    Explicit,
}

impl ExclusionReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Generated => "generated",
            Self::Dependency => "dependency",
            Self::Cache => "cache",
            Self::Sensitive => "sensitive",
            Self::Explicit => "explicit",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::Generated,
            Self::Dependency,
            Self::Cache,
            Self::Sensitive,
            Self::Explicit,
        ]
        .into_iter()
        .find(|reason| reason.as_str() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectFile {
    pub path: String,
    pub language: String,
    pub content: String,
    pub revision: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSnapshot {
    pub project_id: String,
    pub branch: String,
    pub worktree: String,
    pub revision: String,
    pub files: Vec<ProjectFile>,
    pub pending_edits: Vec<String>,
    pub explicit_exclusions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexEntry {
    pub project_id: String,
    pub entry_id: String,
    pub path: String,
    pub language: String,
    pub kind: IndexEntryKind,
    pub symbol_kind: Option<String>,
    pub symbol_name: Option<String>,
    pub signature: Option<String>,
    pub line: Option<u32>,
    pub imports: Vec<String>,
    pub content: String,
    pub content_sha256: String,
    pub revision: String,
    pub branch: String,
    pub worktree: String,
    pub pending_edit: bool,
    pub is_test: bool,
    pub citation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexExclusion {
    pub path: String,
    pub reason: ExclusionReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexBuild {
    pub entries: Vec<IndexEntry>,
    pub exclusions: Vec<IndexExclusion>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvalidationReason {
    Created,
    Deleted,
    Renamed,
    HashChanged,
    RevisionChanged,
    LanguageChanged,
    PendingEdit,
    BranchChanged,
    WorktreeChanged,
}

impl InvalidationReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
            Self::HashChanged => "hash_changed",
            Self::RevisionChanged => "revision_changed",
            Self::LanguageChanged => "language_changed",
            Self::PendingEdit => "pending_edit",
            Self::BranchChanged => "branch_changed",
            Self::WorktreeChanged => "worktree_changed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InvalidationRecord {
    pub path: String,
    pub previous_path: Option<String>,
    pub reason: InvalidationReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InvalidationSet {
    pub records: Vec<InvalidationRecord>,
    pub unchanged_count: usize,
    pub replaced_stale: usize,
}

fn truncate_chars(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

fn validate_language(language: &str) -> bool {
    !language.is_empty()
        && language.len() <= 32
        && language
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
}

pub fn is_index_reference_token(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '/' | '@'))
}

fn validate_index_path(path: &str) -> bool {
    validate_source_path(path)
        && path.chars().count() <= MAX_INDEX_PATH_CHARS
        && !path.contains('\\')
        && !path.ends_with('/')
}

fn validate_exclusion_prefix(prefix: &str) -> bool {
    let trimmed = prefix.strip_suffix('/').unwrap_or(prefix);
    !trimmed.is_empty()
        && trimmed.chars().count() <= MAX_INDEX_PATH_CHARS
        && has_no_control(trimmed)
        && !trimmed.starts_with('/')
        && !trimmed
            .split('/')
            .any(|segment| segment == ".." || segment == ".")
        && !trimmed.contains('\\')
}

pub fn validate_project_snapshot(snapshot: &ProjectSnapshot) -> Result<(), KnowledgeError> {
    let input_error = || KnowledgeError::Rule("knowledge_input");
    if !is_knowledge_token(&snapshot.project_id, 128)
        || !is_index_reference_token(&snapshot.branch, 128)
        || !is_index_reference_token(&snapshot.worktree, 128)
        || !is_index_reference_token(&snapshot.revision, 128)
    {
        return Err(input_error());
    }
    if snapshot.files.len() > MAX_INDEX_FILES
        || snapshot.pending_edits.len() > MAX_INDEX_FILES
        || snapshot.explicit_exclusions.len() > MAX_INDEX_EXCLUSIONS
    {
        return Err(input_error());
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_bytes = 0usize;
    for file in &snapshot.files {
        if !validate_index_path(&file.path)
            || !validate_language(&file.language)
            || !is_knowledge_token(&file.revision, 128)
            || file.content.len() > MAX_INDEX_FILE_BYTES
            || file.content.contains('\0')
            || !has_no_control_or_whitespace(&file.content)
            || !seen.insert(file.path.as_str())
        {
            return Err(input_error());
        }
        total_bytes = total_bytes
            .checked_add(file.content.len())
            .ok_or_else(input_error)?;
        if total_bytes > MAX_INDEX_TOTAL_BYTES {
            return Err(input_error());
        }
    }
    for pending in &snapshot.pending_edits {
        if !validate_index_path(pending) {
            return Err(input_error());
        }
    }
    for prefix in &snapshot.explicit_exclusions {
        if !validate_exclusion_prefix(prefix) {
            return Err(input_error());
        }
    }
    Ok(())
}

pub fn parse_project_snapshot(source: &str) -> Result<ProjectSnapshot, KnowledgeError> {
    let snapshot: ProjectSnapshot =
        serde_json::from_str(source).map_err(|_| KnowledgeError::Rule("knowledge_input"))?;
    validate_project_snapshot(&snapshot)?;
    Ok(snapshot)
}

fn path_segments(path: &str) -> Vec<&str> {
    path.split('/').collect()
}

/// Default exclusions per Round 6 Q90: generated, dependency, cache and
/// sensitive content is excluded before indexing. Explicit exclusions are
/// matched as exact paths or directory prefixes.
pub fn exclusion_reason(path: &str, explicit_exclusions: &[String]) -> Option<ExclusionReason> {
    let lower = path.to_lowercase();
    let segments = path_segments(&lower);
    let file_name = segments.last().copied().unwrap_or("");
    if segments
        .iter()
        .any(|segment| *segment == ".git" || *segment == "secrets")
        || file_name == ".env"
        || file_name.starts_with(".env.")
        || file_name == "id_rsa"
        || file_name.ends_with(".pem")
        || file_name.ends_with(".key")
        || file_name.ends_with(".p12")
    {
        return Some(ExclusionReason::Sensitive);
    }
    if segments.iter().any(|segment| {
        matches!(
            *segment,
            "target" | ".cache" | "__pycache__" | ".pytest_cache"
        )
    }) || file_name.ends_with(".pyc")
        || file_name.ends_with(".pyo")
    {
        return Some(ExclusionReason::Cache);
    }
    if segments
        .iter()
        .any(|segment| matches!(*segment, "node_modules" | "vendor" | ".venv" | "venv"))
    {
        return Some(ExclusionReason::Dependency);
    }
    if segments
        .iter()
        .any(|segment| matches!(*segment, "dist" | "build" | "generated"))
        || file_name.ends_with(".generated.rs")
        || file_name.ends_with(".g.dart")
        || file_name.ends_with(".min.js")
        || file_name.ends_with(".min.css")
    {
        return Some(ExclusionReason::Generated);
    }
    if explicit_exclusions.iter().any(|prefix| {
        let trimmed = prefix.trim_end_matches('/');
        path == prefix || path == trimmed || path.starts_with(&format!("{trimmed}/"))
    }) {
        return Some(ExclusionReason::Explicit);
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Symbol {
    pub kind: String,
    pub name: String,
    pub signature: String,
    pub line: u32,
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn take_identifier(value: &str) -> Option<String> {
    let name: String = value
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if is_identifier(&name) {
        Some(name)
    } else {
        None
    }
}

#[allow(clippy::question_mark)]
fn parse_rust_symbol(trimmed: &str, line: u32) -> Option<Symbol> {
    let mut rest = trimmed.trim_start();
    for prefix in [
        "pub(crate) ",
        "pub(super) ",
        "pub(in crate) ",
        "pub ",
        "async ",
        "unsafe ",
        "extern \"C\" ",
    ] {
        if let Some(stripped) = rest.strip_prefix(prefix) {
            rest = stripped.trim_start();
        }
    }
    let (kind, after) = if let Some(after) = rest.strip_prefix("const fn ") {
        ("function", after)
    } else if let Some(after) = rest.strip_prefix("fn ") {
        ("function", after)
    } else if let Some(after) = rest.strip_prefix("struct ") {
        ("struct", after)
    } else if let Some(after) = rest.strip_prefix("enum ") {
        ("enum", after)
    } else if let Some(after) = rest.strip_prefix("trait ") {
        ("trait", after)
    } else if let Some(after) = rest.strip_prefix("type ") {
        ("type", after)
    } else if let Some(after) = rest.strip_prefix("const ") {
        ("const", after)
    } else if let Some(after) = rest.strip_prefix("static ") {
        ("static", after)
    } else if let Some(after) = rest.strip_prefix("macro_rules! ") {
        ("macro", after)
    } else if let Some(after) = rest.strip_prefix("impl ") {
        let after = if after.starts_with('<') {
            let index = after.find('>')?;
            after[index + 1..].trim_start()
        } else {
            after
        };
        ("impl", after)
    } else {
        return None;
    };
    let name = take_identifier(after)?;
    Some(Symbol {
        kind: kind.to_string(),
        name,
        signature: truncate_chars(trimmed, MAX_INDEX_SIGNATURE_CHARS),
        line,
    })
}

fn parse_python_symbol(trimmed: &str, line: u32) -> Option<Symbol> {
    let rest = trimmed.strip_prefix("async ").unwrap_or(trimmed);
    let (kind, after) = match (rest.strip_prefix("def "), rest.strip_prefix("class ")) {
        (Some(after), _) => ("function", after),
        (_, Some(after)) => ("class", after),
        _ => return None,
    };
    let name = take_identifier(after)?;
    Some(Symbol {
        kind: kind.to_string(),
        name,
        signature: truncate_chars(trimmed, MAX_INDEX_SIGNATURE_CHARS),
        line,
    })
}

fn parse_javascript_symbol(trimmed: &str, line: u32) -> Option<Symbol> {
    let mut rest = trimmed;
    for prefix in ["export default ", "export ", "async "] {
        if let Some(stripped) = rest.strip_prefix(prefix) {
            rest = stripped.trim_start();
        }
    }
    let (kind, after) = if let Some(after) = rest.strip_prefix("function ") {
        ("function", after)
    } else if let Some(after) = rest.strip_prefix("class ") {
        ("class", after)
    } else {
        let after = rest
            .strip_prefix("const ")
            .or_else(|| rest.strip_prefix("let "))
            .or_else(|| rest.strip_prefix("var "))?;
        if rest.contains("=>") || rest.contains("= function") {
            ("function", after)
        } else {
            return None;
        }
    };
    let name = take_identifier(after)?;
    Some(Symbol {
        kind: kind.to_string(),
        name,
        signature: truncate_chars(trimmed, MAX_INDEX_SIGNATURE_CHARS),
        line,
    })
}

fn parse_markdown_symbol(trimmed: &str, line: u32) -> Option<Symbol> {
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = trimmed[hashes..].strip_prefix(' ')?;
    if rest.trim().is_empty() {
        return None;
    }
    Some(Symbol {
        kind: "section".to_string(),
        name: truncate_chars(rest.trim(), 80),
        signature: truncate_chars(trimmed, MAX_INDEX_SIGNATURE_CHARS),
        line,
    })
}

/// Deterministic symbol extraction without language servers or network. Unknown
/// formats are handled conservatively: the file is indexed as content but no
/// symbols are invented.
pub fn extract_symbols(language: &str, content: &str) -> Vec<Symbol> {
    let mut symbols = Vec::new();
    for (index, raw_line) in content.lines().enumerate() {
        if symbols.len() >= MAX_SYMBOLS_PER_FILE {
            break;
        }
        let line_number = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let symbol = match language {
            "rust" => parse_rust_symbol(trimmed, line_number),
            "python" => parse_python_symbol(trimmed, line_number),
            "javascript" => parse_javascript_symbol(trimmed, line_number),
            "markdown" => parse_markdown_symbol(trimmed, line_number),
            _ => None,
        };
        if let Some(symbol) = symbol {
            symbols.push(symbol);
        }
    }
    symbols
}

pub fn extract_imports(language: &str, content: &str) -> Vec<String> {
    let mut imports: Vec<String> = Vec::new();
    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        let is_import = match language {
            "rust" => {
                (trimmed.starts_with("use ") || trimmed.starts_with("pub use "))
                    && trimmed.ends_with(';')
            }
            "python" => trimmed.starts_with("import ") || trimmed.starts_with("from "),
            "javascript" => {
                (trimmed.starts_with("import ") && trimmed.contains(" from "))
                    || trimmed.starts_with("const ") && trimmed.contains("require(")
            }
            _ => false,
        };
        if !is_import {
            continue;
        }
        let value = truncate_chars(trimmed, 200);
        if !imports.iter().any(|existing| existing == &value) {
            imports.push(value);
        }
        if imports.len() >= MAX_INDEX_IMPORTS {
            break;
        }
    }
    imports
}

pub fn is_test_path(path: &str) -> bool {
    let lower = path.to_lowercase();
    let segments: Vec<&str> = lower.split('/').collect();
    let file_name = segments.last().copied().unwrap_or("");
    segments
        .iter()
        .any(|segment| *segment == "tests" || *segment == "test")
        || file_name.starts_with("test_")
        || file_name.ends_with("_test.rs")
        || file_name.ends_with("_test.py")
        || file_name.contains(".test.")
        || file_name.contains(".spec.")
}

pub fn content_sha256(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}

/// Builds the complete derived index from authoritative project sources. The
/// result is deterministic for identical snapshots; rebuilding never involves
/// or destroys user-authored knowledge.
pub fn build_project_index(snapshot: &ProjectSnapshot) -> Result<IndexBuild, KnowledgeError> {
    validate_project_snapshot(snapshot)?;
    let pending: BTreeSet<&str> = snapshot.pending_edits.iter().map(String::as_str).collect();
    let mut entries: Vec<IndexEntry> = Vec::new();
    let mut exclusions: Vec<IndexExclusion> = Vec::new();
    for file in &snapshot.files {
        if let Some(reason) = exclusion_reason(&file.path, &snapshot.explicit_exclusions) {
            exclusions.push(IndexExclusion {
                path: file.path.clone(),
                reason,
            });
            continue;
        }
        let hash = content_sha256(&file.content);
        let imports = extract_imports(&file.language, &file.content);
        let is_test = is_test_path(&file.path);
        let pending_edit = pending.contains(file.path.as_str());
        entries.push(IndexEntry {
            project_id: snapshot.project_id.clone(),
            entry_id: format!("file:{}", file.path),
            path: file.path.clone(),
            language: file.language.clone(),
            kind: IndexEntryKind::File,
            symbol_kind: None,
            symbol_name: None,
            signature: None,
            line: None,
            imports: imports.clone(),
            content: file.content.clone(),
            content_sha256: hash.clone(),
            revision: file.revision.clone(),
            branch: snapshot.branch.clone(),
            worktree: snapshot.worktree.clone(),
            pending_edit,
            is_test,
            citation: format!("{}:1", file.path),
        });
        for symbol in extract_symbols(&file.language, &file.content) {
            entries.push(IndexEntry {
                project_id: snapshot.project_id.clone(),
                entry_id: format!("symbol:{}:{}:{}", file.path, symbol.line, symbol.name),
                path: file.path.clone(),
                language: file.language.clone(),
                kind: IndexEntryKind::Symbol,
                symbol_kind: Some(symbol.kind),
                symbol_name: Some(symbol.name),
                signature: Some(symbol.signature.clone()),
                line: Some(symbol.line),
                imports: Vec::new(),
                content: symbol.signature,
                content_sha256: hash.clone(),
                revision: file.revision.clone(),
                branch: snapshot.branch.clone(),
                worktree: snapshot.worktree.clone(),
                pending_edit,
                is_test,
                citation: format!("{}:{}", file.path, symbol.line),
            });
        }
    }
    exclusions.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(IndexBuild {
        entries,
        exclusions,
    })
}

fn previous_file_entries(entries: &[IndexEntry]) -> BTreeMap<&str, &IndexEntry> {
    let mut files = BTreeMap::new();
    for entry in entries {
        if entry.kind == IndexEntryKind::File {
            files.insert(entry.path.as_str(), entry);
        }
    }
    files
}

/// Computes incremental invalidation of an existing index against a new
/// authoritative snapshot. Reasons follow a fixed precedence so repeated runs
/// report identical records: hash, revision, language, pending edit, branch,
/// worktree. Deleted/created paths with identical content are reported as
/// renames.
pub fn compute_invalidation(
    previous_entries: &[IndexEntry],
    next_snapshot: &ProjectSnapshot,
) -> Result<InvalidationSet, KnowledgeError> {
    let next_build = build_project_index(next_snapshot)?;
    let previous = previous_file_entries(previous_entries);
    let next_files: BTreeMap<&str, &IndexEntry> = next_build
        .entries
        .iter()
        .filter(|entry| entry.kind == IndexEntryKind::File)
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    let deleted: Vec<&str> = previous
        .keys()
        .copied()
        .filter(|path| !next_files.contains_key(path))
        .collect();
    let created: Vec<&str> = next_files
        .keys()
        .copied()
        .filter(|path| !previous.contains_key(path))
        .collect();
    let mut renamed_from: BTreeSet<&str> = BTreeSet::new();
    let mut rename_targets: BTreeMap<&str, &str> = BTreeMap::new();
    for new_path in &created {
        let next_hash = &next_files[new_path].content_sha256;
        if let Some(old_path) = deleted.iter().copied().find(|old_path| {
            !renamed_from.contains(old_path) && &previous[old_path].content_sha256 == next_hash
        }) {
            renamed_from.insert(old_path);
            rename_targets.insert(new_path, old_path);
        }
    }
    let mut records: Vec<InvalidationRecord> = Vec::new();
    let mut unchanged_count = 0usize;
    let mut replaced_stale = 0usize;
    for (path, next_entry) in &next_files {
        if let Some(prev) = previous.get(path) {
            let reason = if prev.content_sha256 != next_entry.content_sha256 {
                Some(InvalidationReason::HashChanged)
            } else if prev.revision != next_entry.revision {
                Some(InvalidationReason::RevisionChanged)
            } else if prev.language != next_entry.language {
                Some(InvalidationReason::LanguageChanged)
            } else if prev.pending_edit != next_entry.pending_edit {
                Some(InvalidationReason::PendingEdit)
            } else if prev.branch != next_entry.branch {
                Some(InvalidationReason::BranchChanged)
            } else if prev.worktree != next_entry.worktree {
                Some(InvalidationReason::WorktreeChanged)
            } else {
                None
            };
            match reason {
                Some(reason) => {
                    replaced_stale += 1;
                    records.push(InvalidationRecord {
                        path: (*path).to_string(),
                        previous_path: None,
                        reason,
                    });
                }
                None => unchanged_count += 1,
            }
        } else if let Some(old_path) = rename_targets.get(*path) {
            replaced_stale += 1;
            records.push(InvalidationRecord {
                path: (*path).to_string(),
                previous_path: Some((*old_path).to_string()),
                reason: InvalidationReason::Renamed,
            });
        } else {
            records.push(InvalidationRecord {
                path: (*path).to_string(),
                previous_path: None,
                reason: InvalidationReason::Created,
            });
        }
    }
    for old_path in deleted {
        if renamed_from.contains(old_path) {
            continue;
        }
        replaced_stale += 1;
        records.push(InvalidationRecord {
            path: old_path.to_string(),
            previous_path: None,
            reason: InvalidationReason::Deleted,
        });
    }
    records.sort_by(|a, b| {
        (a.path.as_str(), a.previous_path.as_deref(), a.reason).cmp(&(
            b.path.as_str(),
            b.previous_path.as_deref(),
            b.reason,
        ))
    });
    Ok(InvalidationSet {
        records,
        unchanged_count,
        replaced_stale,
    })
}

/// Diagnostic lines preserved verbatim for impact summaries: failures,
/// warnings and panics are never folded or invented.
pub fn extract_diagnostics(content: &str) -> Vec<String> {
    let mut diagnostics: Vec<String> = Vec::new();
    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        let lower = trimmed.to_lowercase();
        if lower.contains("error:")
            || lower.contains("warning:")
            || lower.contains("failed")
            || lower.contains("panic")
            || lower.contains("assertion")
        {
            diagnostics.push(truncate_chars(trimmed, 200));
        }
        if diagnostics.len() >= MAX_INDEX_DIAGNOSTICS {
            break;
        }
    }
    diagnostics
}
