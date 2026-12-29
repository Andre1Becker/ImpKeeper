//! Projects and agent profiles (WP18 slice 1, registry contracts).
//!
//! The CLI and the product API create records through the same validation. A
//! record grants no authority by itself: preset and data class are stored for
//! later slices; the autonomy level counts through [`crate::autonomy`].

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::db::Database;

/// Project policy presets (Round 3 Q34). No default: the preset is required;
/// `custom` has no definition yet.
pub const POLICY_PRESETS: [&str; 4] =
    ["local_only", "approved_providers", "standard", "restricted"];
/// Permission profile presets (Round 4 Q45) selectable at creation. The default
/// is the widest, so a choice at creation can only narrow; `custom` has no definition yet.
pub const AUTONOMY_LEVELS: [&str; 5] = [
    "observer",
    "assistant",
    "developer",
    "operator",
    "autonomous",
];
pub const DEFAULT_AUTONOMY_LEVEL: &str = "autonomous";
/// Unclassified project data (Round 22 Q278). Not selectable in this slice.
pub const DEFAULT_DATA_CLASS: &str = "confidential";

const MAX_SLUG_CHARS: usize = 64;
const MAX_NAME_CHARS: usize = 80;
const MAX_INSTRUCTIONS_CHARS: usize = 8000;
const MAX_MODEL_CHARS: usize = 128;
const MAX_ROOT_CHARS: usize = 4096;
const MAX_INDEXING_PATTERNS: usize = 32;
const MAX_PATTERN_CHARS: usize = 256;

/// Q304 knowledge indexing opt-in of a project. Stored only: nothing indexes a
/// project yet, so nothing reads the patterns.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Indexing {
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
}

impl Indexing {
    /// Bounded relative patterns without credential shapes.
    fn validate(&self) -> Result<(), RegistryError> {
        const REFUSED: RegistryError = RegistryError::Invalid("invalid_indexing");
        for list in [&self.include, &self.exclude] {
            if list.len() > MAX_INDEXING_PATTERNS {
                return Err(REFUSED);
            }
            for pattern in list {
                if pattern.is_empty()
                    || pattern.trim() != pattern
                    || pattern.chars().count() > MAX_PATTERN_CHARS
                    || pattern.chars().any(|c| c.is_control() || c == '\\')
                    || pattern.starts_with('/')
                    || pattern.contains("://")
                    || pattern.split('/').any(|segment| segment == "..")
                {
                    return Err(REFUSED);
                }
                screen(pattern)?;
            }
        }
        Ok(())
    }
}

/// Refuses the remote forms of a root: two leading slashes or backslashes
/// (network and UNC) and a `:` before the first `/` (URL scheme, `host:path`).
/// Call it on the given value, before it is joined to a base directory.
pub fn check_local_root(root: &str) -> Result<(), RegistryError> {
    let root = root.trim_start();
    let network = root
        .chars()
        .take(2)
        .filter(|c| matches!(c, '/' | '\\'))
        .count()
        == 2;
    let host = root
        .split('/')
        .next()
        .is_some_and(|first| first.contains(':'));
    if network || host {
        return Err(RegistryError::Invalid("invalid_root"));
    }
    Ok(())
}

/// Input for a new agent profile; also the `[[agent_profiles]]` manifest
/// section.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentProfileDraft {
    pub name: String,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub instructions: Option<String>,
    #[serde(default)]
    pub preferred_model: Option<String>,
    #[serde(default)]
    pub autonomy_level: Option<String>,
}

/// Input for a new project; also the `[[projects]]` manifest section.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectDraft {
    pub name: String,
    #[serde(default)]
    pub slug: Option<String>,
    pub root: String,
    pub policy_preset: String,
    pub agent_profile: String,
    /// Take over state already stored under this project id.
    #[serde(default)]
    pub adopt: bool,
    #[serde(default)]
    pub indexing: Option<Indexing>,
}

/// A validated project and whether it takes over stored state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlannedProject {
    #[serde(flatten)]
    pub record: Project,
    pub adopted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentProfile {
    pub slug: String,
    pub name: String,
    pub instructions: String,
    pub preferred_model: Option<String>,
    pub autonomy_level: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Project {
    pub slug: String,
    pub name: String,
    pub root: String,
    pub policy_preset: String,
    pub data_class: String,
    pub agent_profile: String,
    /// `null`: not opted in.
    pub indexing: Option<Indexing>,
    pub created_at: i64,
}

#[derive(Debug, Error)]
pub enum RegistryError {
    /// A refused field; the payload is the stable label.
    #[error("{0}")]
    Invalid(&'static str),
    #[error("already_exists")]
    AlreadyExists,
    #[error("unknown_agent_profile")]
    UnknownAgentProfile,
    #[error("project_has_state")]
    ProjectHasState,
    #[error("registry_unavailable")]
    Sqlite(#[from] rusqlite::Error),
}

impl RegistryError {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Invalid(label) => label,
            Self::AlreadyExists => "already_exists",
            Self::UnknownAgentProfile => "unknown_agent_profile",
            Self::ProjectHasState => "project_has_state",
            Self::Sqlite(_) => "registry_unavailable",
        }
    }
}

fn line(value: &str, max: usize, label: &'static str) -> Result<String, RegistryError> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(RegistryError::Invalid(label));
    }
    Ok(value.to_string())
}

/// Refuses well-known credential shapes. A narrow screen, not a detector: the
/// registry contracts list what passes.
pub fn screen(value: &str) -> Result<(), RegistryError> {
    // Prefix and the minimum length of the whole token.
    const SHAPES: [(&str, usize); 12] = [
        ("sk-", 23),
        ("ghp_", 24),
        ("gho_", 24),
        ("ghu_", 24),
        ("ghs_", 24),
        ("ghr_", 24),
        ("github_pat_", 30),
        ("glpat-", 26),
        ("xoxb-", 20),
        ("xoxp-", 20),
        ("AKIA", 20),
        ("AIza", 39),
    ];
    let private_key = value.contains("-----BEGIN") && value.contains("PRIVATE KEY-----");
    let token = value
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.'))
        .any(|token| {
            SHAPES
                .iter()
                .any(|(prefix, min)| token.len() >= *min && token.starts_with(prefix))
                // A JSON web token.
                || (token.len() >= 40 && token.starts_with("eyJ") && token.matches('.').count() == 2)
        });
    if private_key || token {
        return Err(RegistryError::Invalid("secret_in_record"));
    }
    Ok(())
}

/// The given slug, or one derived from the name. Same alphabet as a project id.
fn slug(given: Option<&str>, name: &str) -> Result<String, RegistryError> {
    let slug = match given {
        Some(slug) => slug.to_string(),
        None => name
            .to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-"),
    };
    let valid = (1..=MAX_SLUG_CHARS).contains(&slug.len())
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !valid {
        return Err(RegistryError::Invalid("invalid_slug"));
    }
    Ok(slug)
}

impl AgentProfileDraft {
    /// Validates the draft and applies the defaults without touching storage.
    pub fn resolve(&self, created_at: i64) -> Result<AgentProfile, RegistryError> {
        let name = line(&self.name, MAX_NAME_CHARS, "invalid_name")?;
        let slug = slug(self.slug.as_deref(), &name)?;
        let instructions = self.instructions.clone().unwrap_or_default();
        if instructions.chars().count() > MAX_INSTRUCTIONS_CHARS
            || instructions
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            return Err(RegistryError::Invalid("invalid_instructions"));
        }
        let preferred_model = self
            .preferred_model
            .as_deref()
            .map(|model| line(model, MAX_MODEL_CHARS, "invalid_preferred_model"))
            .transpose()?;
        for text in [&name, &slug, &instructions]
            .into_iter()
            .chain(preferred_model.as_ref())
        {
            screen(text)?;
        }
        let autonomy_level = self
            .autonomy_level
            .as_deref()
            .unwrap_or(DEFAULT_AUTONOMY_LEVEL);
        if !AUTONOMY_LEVELS.contains(&autonomy_level) {
            return Err(RegistryError::Invalid("invalid_autonomy_level"));
        }
        Ok(AgentProfile {
            slug,
            name,
            instructions,
            preferred_model,
            autonomy_level: autonomy_level.to_string(),
            created_at,
        })
    }
}

/// An existing directory, or a missing one whose parent exists.
fn check_root(root: &str) -> Result<PathBuf, RegistryError> {
    const REFUSED: RegistryError = RegistryError::Invalid("invalid_root");
    check_local_root(root)?;
    let path = Path::new(root);
    if root.chars().count() > MAX_ROOT_CHARS
        || root.chars().any(char::is_control)
        || !path.is_absolute()
    {
        return Err(REFUSED);
    }
    let usable = match path.symlink_metadata() {
        Ok(_) => path.is_dir(),
        Err(error) => {
            error.kind() == std::io::ErrorKind::NotFound
                && path.file_name().is_some()
                && path.parent().is_some_and(Path::is_dir)
        }
    };
    if usable {
        Ok(path.to_path_buf())
    } else {
        Err(REFUSED)
    }
}

impl ProjectDraft {
    /// Validates the draft and applies the defaults without touching storage.
    /// `root` is checked but neither created nor canonicalized.
    pub fn resolve(&self, created_at: i64) -> Result<Project, RegistryError> {
        let name = line(&self.name, MAX_NAME_CHARS, "invalid_name")?;
        let slug = slug(self.slug.as_deref(), &name)?;
        screen(&name)?;
        screen(&slug)?;
        if !POLICY_PRESETS.contains(&self.policy_preset.as_str()) {
            return Err(RegistryError::Invalid("invalid_policy_preset"));
        }
        check_root(&self.root)?;
        if let Some(indexing) = &self.indexing {
            indexing.validate()?;
        }
        Ok(Project {
            slug,
            name,
            root: self.root.clone(),
            policy_preset: self.policy_preset.clone(),
            data_class: DEFAULT_DATA_CLASS.to_string(),
            agent_profile: self.agent_profile.clone(),
            indexing: self.indexing.clone(),
            created_at,
        })
    }
}

/// Canonical form of a path that may not exist yet.
pub fn canonical_path(path: &Path) -> PathBuf {
    if let Ok(found) = std::fs::canonicalize(path) {
        return found;
    }
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => canonical_path(parent).join(name),
        _ => path,
    }
}

/// Whether one path equals, contains or lies inside the other.
pub fn paths_overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// Refuses a root that reaches the filesystem root, the home directory, a
/// protected file or another project's root.
fn check_reach(conn: &Connection, root: &Path, protected: &[PathBuf]) -> Result<(), RegistryError> {
    const REFUSED: RegistryError = RegistryError::Invalid("invalid_root");
    // Also refuses a root above the home directory; below it is fine.
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
    if root.parent().is_none()
        || home.is_some_and(|h| canonical_path(Path::new(&h)).starts_with(root))
    {
        return Err(REFUSED);
    }
    // The state database and the service's default session store beside it.
    let db = conn
        .path()
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let sessions = db.as_ref().map(|path| {
        let mut path = path.clone().into_os_string();
        path.push(".sessions");
        PathBuf::from(path)
    });
    let setup = setup_files(conn)?;
    if protected
        .iter()
        .chain(db.iter())
        .chain(sessions.iter())
        .chain(setup.iter())
        .any(|path| paths_overlap(root, &canonical_path(path)))
    {
        return Err(REFUSED);
    }
    if !has_registry(conn)? {
        return Ok(());
    }
    let mut statement = conn.prepare("SELECT root_path FROM projects")?;
    let others = statement.query_map([], |row| row.get::<_, String>(0))?;
    for other in others {
        if paths_overlap(root, Path::new(&other?)) {
            return Err(REFUSED);
        }
    }
    Ok(())
}

/// The token, vault, passphrase, provider credential and CA files of the setup
/// record, each also under its own name in case it is a link. Empty before
/// schema 46.
fn setup_files(conn: &Connection) -> Result<Vec<PathBuf>, rusqlite::Error> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'setup_steps')",
        [],
        |row| row.get(0),
    )?;
    if !exists {
        return Ok(Vec::new());
    }
    let details: Vec<String> = conn
        .prepare("SELECT detail FROM setup_steps WHERE step IN ('owner_authentication', 'vault', 'projects')")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut files = Vec::new();
    for detail in details {
        let detail: serde_json::Value = serde_json::from_str(&detail).unwrap_or_default();
        for value in [
            &detail["file"],
            &detail["passphrase_file"],
            &detail["provider"]["credential_file"],
            &detail["provider"]["ca_certificate_file"],
        ] {
            if let Some(path) = value.as_str().map(Path::new) {
                if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
                    files.push(canonical_path(parent).join(name));
                }
                files.push(path.to_path_buf());
            }
        }
    }
    Ok(files)
}

fn has_registry(conn: &Connection) -> Result<bool, rusqlite::Error> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'projects')",
        [],
        |row| row.get(0),
    )
}

/// Whether any table of the state database holds rows of this project id:
/// `(any case, exact)`.
fn stored_state(conn: &Connection, slug: &str) -> Result<(bool, bool), rusqlite::Error> {
    let tables: Vec<String> = conn
        .prepare(
            "SELECT m.name FROM sqlite_master m, pragma_table_info(m.name) c
             WHERE m.type = 'table' AND c.name = 'project_id'",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let (mut any, mut exact) = (false, false);
    for table in tables {
        let (found, same): (i64, i64) = conn.query_row(
            &format!(
                "SELECT COUNT(*), COUNT(CASE WHEN project_id = ?1 COLLATE BINARY THEN 1 END)
                 FROM \"{table}\" WHERE project_id = ?1 COLLATE NOCASE"
            ),
            [slug],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        any |= found > same;
        exact |= same > 0;
    }
    Ok((any, exact))
}

/// Every creation check, read-only; the record carries the canonical root and
/// the stored spelling of its profile.
fn plan(
    conn: &Connection,
    draft: &ProjectDraft,
    created_at: i64,
    protected: &[PathBuf],
    pending: &[String],
) -> Result<PlannedProject, RegistryError> {
    let mut record = draft.resolve(created_at)?;
    // A database before schema 42 has neither table yet.
    let registry = has_registry(conn)?;
    let stored = if registry {
        conn.query_row(
            "SELECT slug FROM agent_profiles WHERE slug = ?1",
            [&record.agent_profile],
            |row| row.get(0),
        )
        .optional()?
    } else {
        None
    };
    record.agent_profile = stored
        .or_else(|| {
            pending
                .iter()
                .find(|slug| slug.eq_ignore_ascii_case(&record.agent_profile))
                .cloned()
        })
        .ok_or(RegistryError::UnknownAgentProfile)?;
    if registry
        && conn
            .query_row(
                "SELECT 1 FROM projects WHERE slug = ?1",
                [&record.slug],
                |_| Ok(()),
            )
            .optional()?
            .is_some()
    {
        return Err(RegistryError::AlreadyExists);
    }
    let root = canonical_path(&check_root(&record.root)?);
    check_reach(conn, &root, protected)?;
    record.root = root
        .to_str()
        .ok_or(RegistryError::Invalid("invalid_root"))?
        .to_string();
    // State under another spelling would not follow the new id: never adopted.
    let (other_case, exact) = stored_state(conn, &record.slug)?;
    if other_case || (exact && !draft.adopt) {
        return Err(RegistryError::ProjectHasState);
    }
    Ok(PlannedProject {
        record,
        adopted: exact,
    })
}

/// The column to select for `indexing`: a database opened read-only may
/// predate schema 47.
fn indexing_column(conn: &Connection) -> Result<&'static str, rusqlite::Error> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('projects') WHERE name = 'indexing')",
        [],
        |row| row.get(0),
    )?;
    Ok(if exists { "indexing" } else { "NULL" })
}

fn read_indexing(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Option<Indexing>> {
    row.get::<_, Option<String>>(index)?
        .map(|text| {
            serde_json::from_str(&text).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    index,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })
        })
        .transpose()
}

fn unique(error: rusqlite::Error) -> RegistryError {
    match error.sqlite_error() {
        Some(e) if e.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY => {
            RegistryError::AlreadyExists
        }
        _ => RegistryError::Sqlite(error),
    }
}

impl Database {
    pub fn has_agent_profile(&self, slug: &str) -> Result<bool, RegistryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM agent_profiles WHERE slug = ?1",
                [slug],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn has_project(&self, slug: &str) -> Result<bool, RegistryError> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM projects WHERE slug = ?1", [slug], |_| Ok(()))
            .optional()?
            .is_some())
    }

    pub fn create_agent_profile(
        &mut self,
        draft: &AgentProfileDraft,
        created_at: i64,
    ) -> Result<AgentProfile, RegistryError> {
        let profile = draft.resolve(created_at)?;
        self.conn
            .execute(
                "INSERT INTO agent_profiles
                     (slug, name, instructions, preferred_model, autonomy_level, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    profile.slug,
                    profile.name,
                    profile.instructions,
                    profile.preferred_model,
                    profile.autonomy_level,
                    profile.created_at
                ],
            )
            .map_err(unique)?;
        Ok(profile)
    }

    /// Validates a project against the stored records without writing.
    /// `protected` names further files no root may reach.
    pub fn plan_project(
        &self,
        draft: &ProjectDraft,
        created_at: i64,
        protected: &[PathBuf],
    ) -> Result<PlannedProject, RegistryError> {
        plan(&self.conn, draft, created_at, protected, &[])
    }

    /// Like [`Self::plan_project`], also accepting the profiles named in
    /// `pending`, which are created before the project, and a database that
    /// has no registry yet.
    pub fn plan_project_with(
        &self,
        draft: &ProjectDraft,
        created_at: i64,
        protected: &[PathBuf],
        pending: &[String],
    ) -> Result<PlannedProject, RegistryError> {
        plan(&self.conn, draft, created_at, protected, pending)
    }

    /// Records a project; a missing root directory is created (and removed
    /// again when the record cannot be written).
    pub fn create_project(
        &mut self,
        draft: &ProjectDraft,
        created_at: i64,
        protected: &[PathBuf],
    ) -> Result<PlannedProject, RegistryError> {
        // Checks and insert share one write transaction.
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let planned = plan(&tx, draft, created_at, protected, &[])?;
        let project = &planned.record;
        let path = Path::new(&project.root);
        let created = !path.is_dir();
        if created {
            std::fs::create_dir(path).map_err(|_| RegistryError::Invalid("invalid_root"))?;
        }
        let indexing = project
            .indexing
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|_| RegistryError::Invalid("invalid_indexing"))?;
        let inserted = tx
            .execute(
                "INSERT INTO projects (slug, name, root_path, policy_preset,
                     data_class, agent_profile, created_at, indexing)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    project.slug,
                    project.name,
                    project.root,
                    project.policy_preset,
                    project.data_class,
                    project.agent_profile,
                    project.created_at,
                    indexing
                ],
            )
            .map_err(unique)
            .and_then(|_| tx.commit().map_err(RegistryError::Sqlite));
        if let Err(error) = inserted {
            if created {
                let _ = std::fs::remove_dir(path);
            }
            return Err(error);
        }
        Ok(planned)
    }

    /// One project with its agent profile.
    pub fn project_with_profile(
        &self,
        slug: &str,
    ) -> Result<Option<(Project, AgentProfile)>, RegistryError> {
        let indexing = match indexing_column(&self.conn)? {
            "NULL" => "NULL",
            _ => "p.indexing",
        };
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT p.slug, p.name, p.root_path, p.policy_preset, p.data_class,
                     p.agent_profile, p.created_at, a.slug, a.name, a.instructions,
                     a.preferred_model, a.autonomy_level, a.created_at, {indexing}
                 FROM projects p JOIN agent_profiles a ON a.slug = p.agent_profile
                 WHERE p.slug = ?1"
                ),
                [slug],
                |row| {
                    Ok((
                        Project {
                            slug: row.get(0)?,
                            name: row.get(1)?,
                            root: row.get(2)?,
                            policy_preset: row.get(3)?,
                            data_class: row.get(4)?,
                            agent_profile: row.get(5)?,
                            created_at: row.get(6)?,
                            indexing: read_indexing(row, 13)?,
                        },
                        AgentProfile {
                            slug: row.get(7)?,
                            name: row.get(8)?,
                            instructions: row.get(9)?,
                            preferred_model: row.get(10)?,
                            autonomy_level: row.get(11)?,
                            created_at: row.get(12)?,
                        },
                    ))
                },
            )
            .optional()?)
    }

    /// At most `limit` agent profiles in ascending slug order.
    pub fn list_agent_profiles(&self, limit: usize) -> Result<Vec<AgentProfile>, RegistryError> {
        let mut statement = self.conn.prepare(
            "SELECT slug, name, instructions, preferred_model, autonomy_level, created_at
             FROM agent_profiles ORDER BY slug LIMIT ?1",
        )?;
        let rows = statement.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
            Ok(AgentProfile {
                slug: row.get(0)?,
                name: row.get(1)?,
                instructions: row.get(2)?,
                preferred_model: row.get(3)?,
                autonomy_level: row.get(4)?,
                created_at: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// At most `limit` projects in ascending slug order.
    pub fn list_projects(&self, limit: usize) -> Result<Vec<Project>, RegistryError> {
        let indexing = indexing_column(&self.conn)?;
        let mut statement = self.conn.prepare(&format!(
            "SELECT slug, name, root_path, policy_preset, data_class, agent_profile, created_at,
                 {indexing}
             FROM projects ORDER BY slug LIMIT ?1"
        ))?;
        let rows = statement.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
            Ok(Project {
                slug: row.get(0)?,
                name: row.get(1)?,
                root: row.get(2)?,
                policy_preset: row.get(3)?,
                data_class: row.get(4)?,
                agent_profile: row.get(5)?,
                created_at: row.get(6)?,
                indexing: read_indexing(row, 7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
