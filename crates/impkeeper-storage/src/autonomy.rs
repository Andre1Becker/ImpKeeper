//! Effective autonomy level and persistent overrides (ADR 0193, registry
//! contracts). Every unreadable or inconsistent state is an error, never a
//! default level.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::db::Database;
use crate::registry::{AUTONOMY_LEVELS, DEFAULT_AUTONOMY_LEVEL, RegistryError};

const UNAVAILABLE: RegistryError = RegistryError::Invalid("autonomy_unavailable");

/// What an override is attached to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutonomyScope {
    Project,
    Profile,
}

impl AutonomyScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Profile => "profile",
        }
    }
}

/// The level that applies and where it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectiveAutonomy {
    pub level: &'static str,
    /// `project_override`, `profile_override`, `profile` or `default`.
    pub source: &'static str,
}

/// A stored record's spelling and its override, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyOverride {
    pub slug: String,
    pub level: Option<&'static str>,
}

fn known(level: &str) -> Option<&'static str> {
    AUTONOMY_LEVELS.into_iter().find(|known| *known == level)
}

fn unavailable(_: rusqlite::Error) -> RegistryError {
    UNAVAILABLE
}

fn read_override(
    conn: &Connection,
    scope: AutonomyScope,
    slug: &str,
) -> Result<AutonomyOverride, RegistryError> {
    let (sql, unknown) = match scope {
        AutonomyScope::Project => (
            "SELECT slug FROM projects WHERE slug = ?1",
            RegistryError::Invalid("unknown_project"),
        ),
        AutonomyScope::Profile => (
            "SELECT slug FROM agent_profiles WHERE slug = ?1",
            RegistryError::UnknownAgentProfile,
        ),
    };
    let slug: String = conn
        .query_row(sql, [slug], |row| row.get(0))
        .optional()
        .map_err(unavailable)?
        .ok_or(unknown)?;
    let level: Option<String> = conn
        .query_row(
            "SELECT level FROM autonomy_overrides WHERE scope = ?1 AND slug = ?2",
            params![scope.as_str(), slug],
            |row| row.get(0),
        )
        .optional()
        .map_err(unavailable)?;
    let level = level
        .map(|level| known(&level).ok_or(UNAVAILABLE))
        .transpose()?;
    Ok(AutonomyOverride { slug, level })
}

impl Database {
    /// Project override, else profile override, else the profile's level, else
    /// [`DEFAULT_AUTONOMY_LEVEL`] for an id without a project record.
    pub fn effective_autonomy(&self, project_id: &str) -> Result<EffectiveAutonomy, RegistryError> {
        // One statement, so the tiers come from one snapshot.
        let row: Option<[Option<String>; 3]> = self
            .conn
            .query_row(
                "SELECT own.level, shared.level, a.autonomy_level
                 FROM projects p
                 LEFT JOIN agent_profiles a ON a.slug = p.agent_profile
                 LEFT JOIN autonomy_overrides own
                     ON own.scope = 'project' AND own.slug = p.slug
                 LEFT JOIN autonomy_overrides shared
                     ON shared.scope = 'profile' AND shared.slug = p.agent_profile
                 WHERE p.slug = ?1",
                [project_id],
                |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?]),
            )
            .optional()
            .map_err(unavailable)?;
        let Some([project, shared, profile]) = row else {
            return Ok(EffectiveAutonomy {
                level: DEFAULT_AUTONOMY_LEVEL,
                source: "default",
            });
        };
        let profile = profile.ok_or(UNAVAILABLE)?;
        let (level, source) = match (project, shared) {
            (Some(level), _) => (level, "project_override"),
            (None, Some(level)) => (level, "profile_override"),
            (None, None) => (profile, "profile"),
        };
        Ok(EffectiveAutonomy {
            level: known(&level).ok_or(UNAVAILABLE)?,
            source,
        })
    }

    pub fn autonomy_override(
        &self,
        scope: AutonomyScope,
        slug: &str,
    ) -> Result<AutonomyOverride, RegistryError> {
        read_override(&self.conn, scope, slug)
    }

    /// Sets (`Some`) or clears (`None`) the override of a stored record, only
    /// while it still is `expected`, so an audited previous value stays true.
    pub fn set_autonomy_override(
        &mut self,
        scope: AutonomyScope,
        slug: &str,
        level: Option<&str>,
        expected: Option<&str>,
        now: i64,
    ) -> Result<(), RegistryError> {
        let level = level
            .map(|level| known(level).ok_or(RegistryError::Invalid("invalid_autonomy_level")))
            .transpose()?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(unavailable)?;
        let current = read_override(&tx, scope, slug)?;
        if current.level != expected {
            return Err(RegistryError::Invalid("autonomy_conflict"));
        }
        match level {
            Some(level) => tx.execute(
                "INSERT INTO autonomy_overrides (scope, slug, level, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (scope, slug)
                 DO UPDATE SET level = excluded.level, updated_at = excluded.updated_at",
                params![scope.as_str(), current.slug, level, now],
            ),
            None => tx.execute(
                "DELETE FROM autonomy_overrides WHERE scope = ?1 AND slug = ?2",
                params![scope.as_str(), current.slug],
            ),
        }
        .map_err(unavailable)?;
        tx.commit().map_err(unavailable)
    }
}
