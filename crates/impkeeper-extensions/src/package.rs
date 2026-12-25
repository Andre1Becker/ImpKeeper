//! Package snapshot, inventory validation and deterministic digests.
//!
//! A snapshot is an in-memory description of a local package: the validated
//! manifest, a bounded file inventory (path, size, SHA-256, kind) and the
//! `SKILL.md` text. Scripts, references, templates and assets are inventoried
//! by metadata only; their content is never read, parsed or executed here.
//!
//! Package validation runs in a fixed order after manifest validation:
//! body size and content, inventory limits and entry shapes, duplicate paths,
//! `SKILL.md` presence and hash agreement, entry-point membership,
//! frontmatter, declared integrity digest.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::frontmatter::{SkillFrontmatter, parse_skill_md};
use crate::manifest::{
    ExtensionType, Manifest, canonical_json, parse_manifest_value, validate_relative_path,
};
use crate::{ExtensionError, rule};

pub const SKILL_FILE_PATH: &str = "SKILL.md";
pub const MAX_BODY_BYTES: usize = 64 * 1024;
pub const MAX_PACKAGE_FILES: usize = 256;
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_PACKAGE_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_SNAPSHOT_BYTES: usize = 1024 * 1024;

// Digest domains for package integrity and permission digests. The
// `synapbench-` prefix is part of the persisted digest input, so both values
// must never change; pin them with a literal test below.
const INTEGRITY_DOMAIN: &str = "synapbench-extension-package-v1\n";
const PERMISSION_DOMAIN: &str = "synapbench-extension-permissions-v1\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FileKind {
    Instructions,
    Reference,
    Script,
    Template,
    Asset,
    Other,
}

pub const FILE_KIND_ORDER: [FileKind; 6] = [
    FileKind::Instructions,
    FileKind::Reference,
    FileKind::Script,
    FileKind::Template,
    FileKind::Asset,
    FileKind::Other,
];

impl FileKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Instructions => "instructions",
            Self::Reference => "reference",
            Self::Script => "script",
            Self::Template => "template",
            Self::Asset => "asset",
            Self::Other => "other",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        FILE_KIND_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

/// Inventory kind of a normalized package path under the published skill
/// adapter rules: the root `SKILL.md` is `instructions`, otherwise the first
/// path segment decides and every other file is `other`. Metadata only.
pub fn file_kind_for_path(path: &str) -> FileKind {
    if path == SKILL_FILE_PATH {
        return FileKind::Instructions;
    }
    match path.split_once('/').map(|(first, _)| first) {
        Some("reference" | "references") => FileKind::Reference,
        Some("scripts") => FileKind::Script,
        Some("templates") => FileKind::Template,
        Some("assets") => FileKind::Asset,
        _ => FileKind::Other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    pub kind: FileKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageSnapshot {
    pub manifest: Manifest,
    pub files: Vec<FileEntry>,
    /// Full `SKILL.md` text (frontmatter and body). Empty when the package
    /// carries no `SKILL.md`. Data only: never executed.
    pub skill_md: String,
    /// Declared lowercase hex SHA-256 package integrity digest.
    pub integrity_digest: String,
}

/// A snapshot that passed every package check, with derived values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedPackage {
    pub snapshot: PackageSnapshot,
    pub integrity_digest: String,
    pub permission_digest: String,
    pub canonical_manifest: String,
    pub frontmatter: Option<SkillFrontmatter>,
}

fn is_hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Lowercase hex SHA-256 of in-memory bytes (inventory content hash).
pub fn content_sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn sha256_hex(bytes: &[u8]) -> String {
    content_sha256(bytes)
}

/// Deterministic package integrity digest: SHA-256 over a domain tag, the
/// canonical manifest JSON and the inventory sorted by path (path, content
/// hash, size and kind per entry).
pub fn compute_integrity_digest(manifest: &Manifest, files: &[FileEntry]) -> String {
    let mut sorted: Vec<&FileEntry> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut hasher = Sha256::new();
    hasher.update(INTEGRITY_DOMAIN.as_bytes());
    hasher.update(canonical_json(&manifest.to_value()).as_bytes());
    hasher.update(b"\n");
    for file in sorted {
        hasher.update(
            format!(
                "{}\0{}\0{}\0{}\n",
                file.path,
                file.sha256,
                file.size,
                file.kind.as_str()
            )
            .as_bytes(),
        );
    }
    hex::encode(hasher.finalize())
}

/// Order-independent digest over everything the manifest requests as
/// authority: permission requests, credential names and declared tool names.
pub fn compute_permission_digest(manifest: &Manifest) -> String {
    let mut lines: BTreeSet<String> = BTreeSet::new();
    for request in &manifest.permissions {
        lines.insert(format!(
            "permission\0{}\0{}",
            request.kind.as_str(),
            request.target
        ));
    }
    for name in &manifest.credentials {
        lines.insert(format!("credential\0{name}"));
    }
    for name in &manifest.tools {
        lines.insert(format!("tool\0{name}"));
    }
    let mut hasher = Sha256::new();
    hasher.update(PERMISSION_DOMAIN.as_bytes());
    for line in lines {
        hasher.update(line.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

impl PackageSnapshot {
    /// Builds a snapshot from in-memory parts: the inventory (size, hash,
    /// kind) is derived from the supplied bytes, `SKILL.md` is added when the
    /// text is non-empty and the integrity digest is computed. Nothing is read
    /// from disk and nothing is executed. The result still needs
    /// [`validate_package`].
    pub fn assemble(
        manifest: Manifest,
        skill_md: &str,
        entries: &[(&str, FileKind, &[u8])],
    ) -> Self {
        let mut files: Vec<FileEntry> = entries
            .iter()
            .map(|(path, kind, bytes)| FileEntry {
                path: (*path).to_string(),
                size: bytes.len() as u64,
                sha256: content_sha256(bytes),
                kind: *kind,
            })
            .collect();
        if !skill_md.is_empty() {
            files.push(FileEntry {
                path: SKILL_FILE_PATH.to_string(),
                size: skill_md.len() as u64,
                sha256: content_sha256(skill_md.as_bytes()),
                kind: FileKind::Instructions,
            });
        }
        let integrity_digest = compute_integrity_digest(&manifest, &files);
        Self {
            manifest,
            files,
            skill_md: skill_md.to_string(),
            integrity_digest,
        }
    }

    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("manifest".into(), self.manifest.to_value());
        map.insert(
            "files".into(),
            Value::Array(
                self.files
                    .iter()
                    .map(|file| {
                        json!({
                            "path": file.path,
                            "size": file.size,
                            "sha256": file.sha256,
                            "kind": file.kind.as_str(),
                        })
                    })
                    .collect(),
            ),
        );
        map.insert("skill_md".into(), json!(self.skill_md));
        map.insert("integrity_digest".into(), json!(self.integrity_digest));
        Value::Object(map)
    }
}

/// Decodes snapshot JSON (`manifest`, `files`, `skill_md`, `integrity_digest`)
/// and strictly validates the manifest. Package-level checks run in
/// [`validate_package`].
pub fn parse_package_snapshot(text: &str) -> Result<PackageSnapshot, ExtensionError> {
    if text.len() > MAX_SNAPSHOT_BYTES {
        return Err(rule("extension_snapshot_size"));
    }
    let value: Value = serde_json::from_str(text).map_err(|_| rule("extension_snapshot_parse"))?;
    let map = value
        .as_object()
        .ok_or_else(|| rule("extension_snapshot_parse"))?;
    const KEYS: [&str; 4] = ["manifest", "files", "skill_md", "integrity_digest"];
    if map.keys().any(|key| !KEYS.contains(&key.as_str())) {
        return Err(rule("extension_snapshot_unknown_key"));
    }
    if KEYS.iter().any(|key| !map.contains_key(*key)) {
        return Err(rule("extension_snapshot_missing_key"));
    }
    let manifest = parse_manifest_value(&map["manifest"])?;
    let file_values = map["files"]
        .as_array()
        .ok_or_else(|| rule("extension_snapshot_parse"))?;
    if file_values.len() > MAX_PACKAGE_FILES {
        return Err(rule("extension_file_limit"));
    }
    let mut files = Vec::with_capacity(file_values.len());
    for item in file_values {
        let entry = item
            .as_object()
            .ok_or_else(|| rule("extension_snapshot_parse"))?;
        const FILE_KEYS: [&str; 4] = ["path", "size", "sha256", "kind"];
        if entry.keys().any(|key| !FILE_KEYS.contains(&key.as_str())) {
            return Err(rule("extension_snapshot_unknown_key"));
        }
        if FILE_KEYS.iter().any(|key| !entry.contains_key(*key)) {
            return Err(rule("extension_snapshot_missing_key"));
        }
        let path = entry["path"]
            .as_str()
            .ok_or_else(|| rule("extension_snapshot_parse"))?;
        let size = entry["size"]
            .as_u64()
            .ok_or_else(|| rule("extension_snapshot_parse"))?;
        let sha256 = entry["sha256"]
            .as_str()
            .ok_or_else(|| rule("extension_snapshot_parse"))?;
        let kind = entry["kind"]
            .as_str()
            .and_then(FileKind::from_label)
            .ok_or_else(|| rule("extension_file_kind"))?;
        files.push(FileEntry {
            path: path.to_string(),
            size,
            sha256: sha256.to_string(),
            kind,
        });
    }
    let skill_md = map["skill_md"]
        .as_str()
        .ok_or_else(|| rule("extension_snapshot_parse"))?
        .to_string();
    let integrity_digest = map["integrity_digest"]
        .as_str()
        .ok_or_else(|| rule("extension_snapshot_parse"))?
        .to_string();
    Ok(PackageSnapshot {
        manifest,
        files,
        skill_md,
        integrity_digest,
    })
}

/// Validates a snapshot and derives its digests. Never reads package files.
pub fn validate_package(snapshot: &PackageSnapshot) -> Result<ValidatedPackage, ExtensionError> {
    let manifest = &snapshot.manifest;
    // 1. body size and content
    if snapshot.skill_md.len() > MAX_BODY_BYTES {
        return Err(rule("extension_body_size"));
    }
    if snapshot
        .skill_md
        .chars()
        .any(|c| c == '\0' || (c.is_control() && !matches!(c, '\n' | '\t' | '\r')))
    {
        return Err(rule("extension_body_content"));
    }
    // 2. inventory limits and entry shapes, one check over the whole list per
    // label so the published validation order is the label order.
    if snapshot.files.len() > MAX_PACKAGE_FILES {
        return Err(rule("extension_file_limit"));
    }
    for file in &snapshot.files {
        validate_relative_path(&file.path, "extension_path")?;
    }
    for file in &snapshot.files {
        if file.size > MAX_FILE_BYTES {
            return Err(rule("extension_file_size"));
        }
    }
    let mut total: u64 = 0;
    for file in &snapshot.files {
        total = total.saturating_add(file.size);
    }
    if total > MAX_PACKAGE_BYTES {
        return Err(rule("extension_package_size"));
    }
    for file in &snapshot.files {
        if !is_hex_digest(&file.sha256) {
            return Err(rule("extension_file_hash"));
        }
    }
    for file in &snapshot.files {
        if (file.kind == FileKind::Instructions) != (file.path == SKILL_FILE_PATH) {
            return Err(rule("extension_file_kind"));
        }
    }
    // 3. duplicate paths (exact and case-insensitive)
    let mut seen = BTreeSet::new();
    for file in &snapshot.files {
        if !seen.insert(file.path.to_ascii_lowercase()) {
            return Err(rule("extension_path_duplicate"));
        }
    }
    // 4. SKILL.md presence and agreement with the inventory
    let skill_entry = snapshot
        .files
        .iter()
        .find(|file| file.path == SKILL_FILE_PATH);
    if manifest.extension_type == ExtensionType::Skill
        && (skill_entry.is_none() || snapshot.skill_md.is_empty())
    {
        return Err(rule("extension_skill_missing"));
    }
    match skill_entry {
        Some(entry) => {
            if entry.size != snapshot.skill_md.len() as u64
                || entry.sha256 != sha256_hex(snapshot.skill_md.as_bytes())
            {
                return Err(rule("extension_integrity_mismatch"));
            }
        }
        None => {
            if !snapshot.skill_md.is_empty() {
                return Err(rule("extension_integrity_mismatch"));
            }
        }
    }
    // 5. entry points must be inventoried
    for entry in &manifest.entry_points {
        if !snapshot.files.iter().any(|file| file.path == entry.path) {
            return Err(rule("extension_entry_point"));
        }
    }
    // 6. strict frontmatter for skills
    let frontmatter = if manifest.extension_type == ExtensionType::Skill {
        let (frontmatter, _body) = parse_skill_md(&snapshot.skill_md)?;
        if frontmatter.name != manifest.id
            || frontmatter
                .version
                .as_deref()
                .is_some_and(|version| version != manifest.version.to_string())
        {
            return Err(rule("extension_frontmatter_mismatch"));
        }
        Some(frontmatter)
    } else {
        None
    };
    // 7. declared integrity digest
    if !is_hex_digest(&snapshot.integrity_digest) {
        return Err(rule("extension_digest_format"));
    }
    let integrity_digest = compute_integrity_digest(manifest, &snapshot.files);
    if integrity_digest != snapshot.integrity_digest {
        return Err(rule("extension_integrity_mismatch"));
    }
    Ok(ValidatedPackage {
        snapshot: snapshot.clone(),
        integrity_digest,
        permission_digest: compute_permission_digest(manifest),
        canonical_manifest: manifest.canonical_json(),
        frontmatter,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_kinds_follow_the_first_path_segment() {
        for (path, kind) in [
            ("SKILL.md", FileKind::Instructions),
            ("skill.md", FileKind::Other),
            ("docs/SKILL.md", FileKind::Other),
            ("reference/a.md", FileKind::Reference),
            ("references/deep/a.md", FileKind::Reference),
            ("scripts/run.sh", FileKind::Script),
            ("scripts", FileKind::Other),
            ("templates/t.txt", FileKind::Template),
            ("assets/logo.png", FileKind::Asset),
            ("src/scripts/run.sh", FileKind::Other),
            ("LICENSE.txt", FileKind::Other),
        ] {
            assert_eq!(file_kind_for_path(path), kind, "{path}");
        }
    }

    #[test]
    fn digest_domains_keep_the_legacy_synapbench_prefix() {
        // The digest domains are persisted input; renaming them would change
        // every pre-rename package integrity and permission digest.
        assert_eq!(INTEGRITY_DOMAIN, "synapbench-extension-package-v1\n");
        assert_eq!(PERMISSION_DOMAIN, "synapbench-extension-permissions-v1\n");
    }
}
