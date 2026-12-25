//! WP09 slice 2: strict project extension lockfile, deterministic lock
//! revision digest, exact-version/exact-revision pin validation, dependency
//! closure (missing, version and cycle refusals), permission and dependency
//! differences and update-candidate comparison.
//!
//! The module is pure: it reads no file, opens no network connection, spawns
//! no process and reads no ambient clock. Lockfiles carry identity, versions,
//! opaque revision tokens and digests only; credentials and configuration
//! values are rejected by the exact key set. The `.impkeeper/extensions.lock`
//! path is a trusted-host convention: this crate receives lockfile text in
//! memory.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::manifest::{
    Dependency, Manifest, PermissionRequest, Platform, SemVer, canonical_json, is_extension_id,
    is_host_token,
};
use crate::{ExtensionError, rule};

pub const LOCKFILE_SCHEMA_VERSION: u32 = 1;
pub const MAX_LOCKFILE_BYTES: usize = 128 * 1024;
pub const MAX_LOCK_ENTRIES: usize = 64;
pub const MAX_LOCK_DEPENDENCIES: usize = 16;
pub const MAX_REVISION_CHARS: usize = 64;

// Digest domain for lock revision digests. The `synapbench-` prefix is part of
// the persisted digest input: digests computed before the rename must stay
// stable, so the value must never change. Pin it with a literal test below.
const LOCK_DOMAIN: &str = "synapbench-extension-lock-v1\n";

const TOP_KEYS: [&str; 2] = ["schema_version", "entries"];
const ENTRY_REQUIRED_KEYS: [&str; 6] = [
    "id",
    "version",
    "integrity_digest",
    "permission_digest",
    "pinned",
    "dependencies",
];
const ENTRY_OPTIONAL_KEYS: [&str; 1] = ["revision"];
const DEPENDENCY_KEYS: [&str; 3] = ["id", "version", "integrity_digest"];

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// One resolved dependency inside a lock entry: exact id, exact version and
/// the integrity digest the dependency must resolve to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockDependency {
    pub id: String,
    pub version: SemVer,
    pub integrity_digest: String,
}

/// One locked extension: exact version, optional exact source revision token,
/// integrity and permission digests, explicit pin flag and dependencies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockEntry {
    pub id: String,
    pub version: SemVer,
    pub revision: Option<String>,
    pub integrity_digest: String,
    pub permission_digest: String,
    pub pinned: bool,
    pub dependencies: Vec<LockDependency>,
}

/// Project lockfile. Entries are kept sorted by `(id, version)` and
/// dependencies by `(id, version)` so its canonical form is deterministic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lockfile {
    pub schema_version: u32,
    pub entries: Vec<LockEntry>,
}

impl LockDependency {
    pub fn to_value(&self) -> Value {
        json!({
            "id": self.id,
            "version": self.version.to_string(),
            "integrity_digest": self.integrity_digest,
        })
    }
}

impl LockEntry {
    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("id".into(), json!(self.id));
        map.insert("version".into(), json!(self.version.to_string()));
        if let Some(revision) = &self.revision {
            map.insert("revision".into(), json!(revision));
        }
        map.insert("integrity_digest".into(), json!(self.integrity_digest));
        map.insert("permission_digest".into(), json!(self.permission_digest));
        map.insert("pinned".into(), json!(self.pinned));
        map.insert(
            "dependencies".into(),
            Value::Array(
                self.dependencies
                    .iter()
                    .map(LockDependency::to_value)
                    .collect(),
            ),
        );
        Value::Object(map)
    }
}

impl Lockfile {
    /// Canonical sorted form used for storage and the revision digest.
    pub fn canonicalized(&self) -> Self {
        let mut lock = self.clone();
        for entry in &mut lock.entries {
            entry
                .dependencies
                .sort_by(|a, b| a.id.cmp(&b.id).then_with(|| a.version.cmp(&b.version)));
        }
        lock.entries
            .sort_by(|a, b| a.id.cmp(&b.id).then_with(|| a.version.cmp(&b.version)));
        lock
    }

    pub fn to_value(&self) -> Value {
        let lock = self.canonicalized();
        let mut map = Map::new();
        map.insert("schema_version".into(), json!(self.schema_version));
        map.insert(
            "entries".into(),
            Value::Array(lock.entries.iter().map(LockEntry::to_value).collect()),
        );
        Value::Object(map)
    }

    pub fn canonical_json(&self) -> String {
        canonical_json(&self.to_value())
    }

    /// Deterministic digest of the canonical lockfile, stored with each lock
    /// revision.
    pub fn revision_digest(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(LOCK_DOMAIN.as_bytes());
        hasher.update(self.canonical_json().as_bytes());
        hex::encode(hasher.finalize())
    }
}

fn check_keys(
    map: &Map<String, Value>,
    required: &[&str],
    optional: &[&str],
) -> Result<(), ExtensionError> {
    for key in map.keys() {
        if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {
            return Err(rule("extension_lockfile_unknown_key"));
        }
    }
    for key in required {
        if !map.contains_key(*key) {
            return Err(rule("extension_lockfile_missing_key"));
        }
    }
    Ok(())
}

fn field_str<'a>(map: &'a Map<String, Value>, key: &str) -> Result<&'a str, ExtensionError> {
    map.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| rule("extension_lockfile_field"))
}

fn parse_entry(value: &Value) -> Result<LockEntry, ExtensionError> {
    let map = value
        .as_object()
        .ok_or_else(|| rule("extension_lockfile_field"))?;
    // 1. entry key set, then every dependency key set before any typed or
    // semantic validation (fixed validation order).
    check_keys(map, &ENTRY_REQUIRED_KEYS, &ENTRY_OPTIONAL_KEYS)?;
    let raw_dependencies = map
        .get("dependencies")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_lockfile_field"))?;
    for raw in raw_dependencies {
        if let Some(dep) = raw.as_object() {
            check_keys(dep, &DEPENDENCY_KEYS, &[])?;
        }
    }
    // 2. typed decode of the entry fields.
    let id = field_str(map, "id")?;
    let version_text = field_str(map, "version")?;
    let integrity_digest = field_str(map, "integrity_digest")?;
    let permission_digest = field_str(map, "permission_digest")?;
    let pinned = map
        .get("pinned")
        .and_then(Value::as_bool)
        .ok_or_else(|| rule("extension_lockfile_field"))?;
    let revision = match map.get("revision") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .ok_or_else(|| rule("extension_lockfile_field"))?
                .to_string(),
        ),
    };
    // 3. entry identity, version, revision and digest fields.
    if !is_extension_id(id) {
        return Err(rule("extension_lockfile_id"));
    }
    let version = SemVer::parse(version_text).map_err(|_| rule("extension_lockfile_version"))?;
    if version.to_string() != version_text {
        return Err(rule("extension_lockfile_version"));
    }
    if let Some(revision) = &revision
        && !is_host_token(revision, MAX_REVISION_CHARS)
    {
        return Err(rule("extension_lockfile_revision"));
    }
    if pinned && revision.is_none() {
        return Err(rule("extension_lockfile_revision"));
    }
    if !is_digest(integrity_digest) || !is_digest(permission_digest) {
        return Err(rule("extension_lockfile_digest"));
    }
    // 4. dependency shape, count, ids, versions, self references, duplicates
    // and digests.
    if raw_dependencies.len() > MAX_LOCK_DEPENDENCIES {
        return Err(rule("extension_lockfile_dependency"));
    }
    let mut dependencies = Vec::with_capacity(raw_dependencies.len());
    let mut seen: BTreeSet<(String, SemVer)> = BTreeSet::new();
    for raw in raw_dependencies {
        let dep = raw
            .as_object()
            .ok_or_else(|| rule("extension_lockfile_dependency"))?;
        let dep_id = dep
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| rule("extension_lockfile_dependency"))?;
        let dep_version_text = dep
            .get("version")
            .and_then(Value::as_str)
            .ok_or_else(|| rule("extension_lockfile_dependency"))?;
        let dep_digest = dep
            .get("integrity_digest")
            .and_then(Value::as_str)
            .ok_or_else(|| rule("extension_lockfile_dependency"))?;
        if !is_extension_id(dep_id) || dep_id == id {
            return Err(rule("extension_lockfile_dependency"));
        }
        let dep_version =
            SemVer::parse(dep_version_text).map_err(|_| rule("extension_lockfile_dependency"))?;
        if dep_version.to_string() != dep_version_text {
            return Err(rule("extension_lockfile_dependency"));
        }
        if !is_digest(dep_digest) {
            return Err(rule("extension_lockfile_dependency"));
        }
        if !seen.insert((dep_id.to_string(), dep_version)) {
            return Err(rule("extension_lockfile_dependency"));
        }
        dependencies.push(LockDependency {
            id: dep_id.to_string(),
            version: dep_version,
            integrity_digest: dep_digest.to_string(),
        });
    }
    Ok(LockEntry {
        id: id.to_string(),
        version,
        revision,
        integrity_digest: integrity_digest.to_string(),
        permission_digest: permission_digest.to_string(),
        pinned,
        dependencies,
    })
}

/// Strictly parses a lockfile. Fixed validation order: size, JSON syntax,
/// key sets, typed decode, schema version, entry count, then each entry in
/// document order (key sets, typed decode, identity, version, revision,
/// digests, dependencies), then duplicate entries.
pub fn parse_lockfile(text: &str) -> Result<Lockfile, ExtensionError> {
    if text.len() > MAX_LOCKFILE_BYTES {
        return Err(rule("extension_lockfile_size"));
    }
    let value: Value = serde_json::from_str(text).map_err(|_| rule("extension_lockfile_parse"))?;
    let map = value
        .as_object()
        .ok_or_else(|| rule("extension_lockfile_parse"))?;
    check_keys(map, &TOP_KEYS, &[])?;
    let schema_version = map
        .get("schema_version")
        .and_then(Value::as_u64)
        .ok_or_else(|| rule("extension_lockfile_field"))?;
    let raw_entries = map
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_lockfile_field"))?;
    if schema_version != u64::from(LOCKFILE_SCHEMA_VERSION) {
        return Err(rule("extension_lockfile_schema"));
    }
    if raw_entries.is_empty() || raw_entries.len() > MAX_LOCK_ENTRIES {
        return Err(rule("extension_lockfile_entries"));
    }
    let mut entries = Vec::with_capacity(raw_entries.len());
    for raw in raw_entries {
        entries.push(parse_entry(raw)?);
    }
    let mut seen: BTreeSet<(String, SemVer)> = BTreeSet::new();
    for entry in &entries {
        if !seen.insert((entry.id.clone(), entry.version)) {
            return Err(rule("extension_lockfile_duplicate"));
        }
    }
    Ok(Lockfile {
        schema_version: schema_version as u32,
        entries,
    }
    .canonicalized())
}

/// Validates the dependency closure: every dependency must resolve to an
/// entry with the exact id and exact version and matching integrity digest
/// (`extension_dependency_missing`, `extension_dependency_version`), and the
/// resolved graph must be acyclic (`extension_dependency_cycle`).
pub fn check_dependencies(lock: &Lockfile) -> Result<(), ExtensionError> {
    let lock = lock.canonicalized();
    let mut by_id: BTreeMap<&str, &LockEntry> = BTreeMap::new();
    let mut by_key: BTreeMap<(&str, SemVer), &LockEntry> = BTreeMap::new();
    for entry in &lock.entries {
        by_id.entry(entry.id.as_str()).or_insert(entry);
        by_key.insert((entry.id.as_str(), entry.version), entry);
    }
    for entry in &lock.entries {
        for dep in &entry.dependencies {
            if !by_id.contains_key(dep.id.as_str()) {
                return Err(rule("extension_dependency_missing"));
            }
            let Some(target) = by_key.get(&(dep.id.as_str(), dep.version)) else {
                return Err(rule("extension_dependency_version"));
            };
            if target.integrity_digest != dep.integrity_digest {
                return Err(rule("extension_dependency_missing"));
            }
        }
    }
    // Depth-first cycle detection over resolved edges (iterative to avoid
    // recursion on a bounded but adversarial graph).
    let mut state: BTreeMap<(&str, SemVer), u8> = BTreeMap::new();
    for entry in &lock.entries {
        let root = (entry.id.as_str(), entry.version);
        if state.get(&root).copied().unwrap_or(0) != 0 {
            continue;
        }
        let mut stack: Vec<((&str, SemVer), usize)> = vec![(root, 0)];
        state.insert(root, 1);
        while let Some((node, index)) = stack.last_mut() {
            let current = by_key
                .get(node)
                .copied()
                .ok_or_else(|| rule("extension_lockfile_payload"))?;
            if *index >= current.dependencies.len() {
                state.insert(*node, 2);
                stack.pop();
                continue;
            }
            let dep = &current.dependencies[*index];
            *index += 1;
            let next = (dep.id.as_str(), dep.version);
            match state.get(&next).copied().unwrap_or(0) {
                0 => {
                    state.insert(next, 1);
                    stack.push((next, 0));
                }
                1 => return Err(rule("extension_dependency_cycle")),
                _ => {}
            }
        }
    }
    Ok(())
}

/// Exact permission-set difference between two manifests: sorted added and
/// removed permission requests, credential names and declared tool names.
/// `permission_increase` is true iff anything is added.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PermissionDiff {
    pub added_permissions: Vec<PermissionRequest>,
    pub removed_permissions: Vec<PermissionRequest>,
    pub added_credentials: Vec<String>,
    pub removed_credentials: Vec<String>,
    pub added_tools: Vec<String>,
    pub removed_tools: Vec<String>,
    pub permission_increase: bool,
}

impl PermissionDiff {
    pub fn to_value(&self) -> Value {
        json!({
            "added_permissions": self.added_permissions.iter().map(|p| json!({"kind": p.kind.as_str(), "target": p.target})).collect::<Vec<_>>(),
            "removed_permissions": self.removed_permissions.iter().map(|p| json!({"kind": p.kind.as_str(), "target": p.target})).collect::<Vec<_>>(),
            "added_credentials": self.added_credentials,
            "removed_credentials": self.removed_credentials,
            "added_tools": self.added_tools,
            "removed_tools": self.removed_tools,
            "permission_increase": self.permission_increase,
        })
    }
}

pub fn permission_diff(current: &Manifest, candidate: &Manifest) -> PermissionDiff {
    let current_perms: BTreeSet<&PermissionRequest> = current.permissions.iter().collect();
    let candidate_perms: BTreeSet<&PermissionRequest> = candidate.permissions.iter().collect();
    let added_permissions: Vec<PermissionRequest> = candidate_perms
        .difference(&current_perms)
        .map(|request| (*request).clone())
        .collect();
    let removed_permissions: Vec<PermissionRequest> = current_perms
        .difference(&candidate_perms)
        .map(|request| (*request).clone())
        .collect();
    let current_credentials: BTreeSet<&str> =
        current.credentials.iter().map(String::as_str).collect();
    let candidate_credentials: BTreeSet<&str> =
        candidate.credentials.iter().map(String::as_str).collect();
    let added_credentials: Vec<String> = candidate_credentials
        .difference(&current_credentials)
        .map(|name| (*name).to_string())
        .collect();
    let removed_credentials: Vec<String> = current_credentials
        .difference(&candidate_credentials)
        .map(|name| (*name).to_string())
        .collect();
    let current_tools: BTreeSet<&str> = current.tools.iter().map(String::as_str).collect();
    let candidate_tools: BTreeSet<&str> = candidate.tools.iter().map(String::as_str).collect();
    let added_tools: Vec<String> = candidate_tools
        .difference(&current_tools)
        .map(|name| (*name).to_string())
        .collect();
    let removed_tools: Vec<String> = current_tools
        .difference(&candidate_tools)
        .map(|name| (*name).to_string())
        .collect();
    let permission_increase =
        !added_permissions.is_empty() || !added_credentials.is_empty() || !added_tools.is_empty();
    PermissionDiff {
        added_permissions,
        removed_permissions,
        added_credentials,
        removed_credentials,
        added_tools,
        removed_tools,
        permission_increase,
    }
}

/// Exact manifest dependency difference (id and version pairs).
pub fn dependency_diff(
    current: &Manifest,
    candidate: &Manifest,
) -> (Vec<Dependency>, Vec<Dependency>) {
    let key = |dep: &Dependency| (dep.id.clone(), dep.version);
    let current_set: BTreeSet<(String, SemVer)> = current.dependencies.iter().map(key).collect();
    let candidate_set: BTreeSet<(String, SemVer)> =
        candidate.dependencies.iter().map(key).collect();
    let to_dep = |(id, version): &(String, SemVer)| Dependency {
        id: id.clone(),
        version: *version,
    };
    let added = candidate_set.difference(&current_set).map(to_dep).collect();
    let removed = current_set.difference(&candidate_set).map(to_dep).collect();
    (added, removed)
}

/// A candidate is an update candidate when it has a higher version or a
/// different permission-set digest than the locked entry.
pub fn is_update_candidate(
    current_version: SemVer,
    current_permission_digest: &str,
    candidate_version: SemVer,
    candidate_permission_digest: &str,
) -> bool {
    candidate_version > current_version || candidate_permission_digest != current_permission_digest
}

/// Declared platform compatibility against the fixture host platform (Linux):
/// `any` or `linux`.
pub fn platform_compatible(manifest: &Manifest) -> bool {
    manifest
        .compatibility
        .platforms
        .iter()
        .any(|platform| matches!(platform, Platform::Any | Platform::Linux))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_domain_keeps_the_legacy_synapbench_prefix() {
        // The digest domain is persisted input; renaming it would change every
        // pre-rename lock revision digest.
        assert_eq!(LOCK_DOMAIN, "synapbench-extension-lock-v1\n");
    }
}
