//! Projects and agent profiles (WP18 slice 1, registry contracts).
//!
//! The CLI and the product API create records through the same validation. A
//! record grants no authority: preset, autonomy level and data class are
//! stored for later slices and nothing enforces them yet.

use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::db::Database;

/// Project policy presets (Round 3 Q34). No default: the preset is required;
/// `custom` has no definition yet.
pub const POLICY_PRESETS: [&str; 4] =
    ["local_only", "approved_providers", "standard", "restricted"];
/// Permission profile presets (Round 4 Q45) selectable at creation. The default
/// is the widest, so a choice can only narrow; `custom` has no definition yet.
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
    #[error("registry_unavailable")]
    Sqlite(#[from] rusqlite::Error),
}

impl RegistryError {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Invalid(label) => label,
            Self::AlreadyExists => "already_exists",
            Self::UnknownAgentProfile => "unknown_agent_profile",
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
        if !POLICY_PRESETS.contains(&self.policy_preset.as_str()) {
            return Err(RegistryError::Invalid("invalid_policy_preset"));
        }
        check_root(&self.root)?;
        Ok(Project {
            slug,
            name,
            root: self.root.clone(),
            policy_preset: self.policy_preset.clone(),
            data_class: DEFAULT_DATA_CLASS.to_string(),
            agent_profile: self.agent_profile.clone(),
            created_at,
        })
    }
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

    /// Records a project; a missing root directory is created (and removed
    /// again when the record cannot be written).
    pub fn create_project(
        &mut self,
        draft: &ProjectDraft,
        created_at: i64,
    ) -> Result<Project, RegistryError> {
        const REFUSED: RegistryError = RegistryError::Invalid("invalid_root");
        let mut project = draft.resolve(created_at)?;
        if !self.has_agent_profile(&project.agent_profile)? {
            return Err(RegistryError::UnknownAgentProfile);
        }
        if self.has_project(&project.slug)? {
            return Err(RegistryError::AlreadyExists);
        }
        let path = check_root(&project.root)?;
        let created = !path.is_dir();
        if created {
            std::fs::create_dir(&path).map_err(|_| REFUSED)?;
        }
        let inserted = std::fs::canonicalize(&path)
            .ok()
            .and_then(|root| root.to_str().map(str::to_string))
            .ok_or(REFUSED)
            .and_then(|root| {
                project.root = root;
                self.conn
                    .execute(
                        "INSERT INTO projects (slug, name, root_path, policy_preset,
                             data_class, agent_profile, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![
                            project.slug,
                            project.name,
                            project.root,
                            project.policy_preset,
                            project.data_class,
                            project.agent_profile,
                            project.created_at
                        ],
                    )
                    .map_err(unique)
            });
        if let Err(error) = inserted {
            if created {
                let _ = std::fs::remove_dir(&path);
            }
            return Err(error);
        }
        Ok(project)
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
        let mut statement = self.conn.prepare(
            "SELECT slug, name, root_path, policy_preset, data_class, agent_profile, created_at
             FROM projects ORDER BY slug LIMIT ?1",
        )?;
        let rows = statement.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
            Ok(Project {
                slug: row.get(0)?,
                name: row.get(1)?,
                root: row.get(2)?,
                policy_preset: row.get(3)?,
                data_class: row.get(4)?,
                agent_profile: row.get(5)?,
                created_at: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
