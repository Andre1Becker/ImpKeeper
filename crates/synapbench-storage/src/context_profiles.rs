//! WP07 slice 3: context profiles at global, project, agent and task scope.
//!
//! Every API is an explicit trusted-host call, is schema-19 gated (failing
//! closed on schema 18 or a missing table), validates scope keys and
//! narrowing precedence before any write, redacts identity and settings
//! payloads fail-closed, and never calls a provider, model, worker or network.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use synapbench_context::{
    ContextError, ContextProfileName, ProfileScope, ProfileSettings, intersect_profile_settings,
    narrow_profile_settings, profile_settings_for, resolve_profile_chain,
    validate_profile_settings,
};
use synapbench_core::clock::Clock;
use synapbench_core::quota::MAX_QUOTA_TOKEN_CHARS;
use synapbench_core::redaction::PayloadRedactor;

use crate::db::{Database, load_task};
use crate::error::StorageError;
use crate::orchestrator::table_exists;
use crate::quota::validate_token;

pub const CONTEXT_PROFILE_SCHEMA_REASON: &str = "context_profile_schema";
pub const CONTEXT_PROFILE_TABLES: [&str; 1] = ["context_profiles"];
const CONTEXT_PROFILE_COLUMNS: [&str; 6] = [
    "scope",
    "project_id",
    "scope_id",
    "profile",
    "settings",
    "updated_at",
];
const GLOBAL_SCOPE_ID: &str = "global";

pub(crate) fn has_context_profile_schema(conn: &Connection) -> Result<bool, StorageError> {
    if !table_exists(conn, CONTEXT_PROFILE_TABLES[0])? {
        return Ok(false);
    }
    let mut stmt = conn.prepare("PRAGMA table_info(context_profiles)")?;
    let columns: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    if columns != CONTEXT_PROFILE_COLUMNS {
        return Err(StorageError::Context(CONTEXT_PROFILE_SCHEMA_REASON));
    }
    Ok(true)
}

pub(crate) fn require_context_profile_schema(conn: &Connection) -> Result<(), StorageError> {
    if !has_context_profile_schema(conn)? {
        return Err(StorageError::Context(CONTEXT_PROFILE_SCHEMA_REASON));
    }
    Ok(())
}

fn validate_identity_token(
    label: &'static str,
    value: &str,
    max: usize,
) -> Result<(), StorageError> {
    validate_token(label, value, max).map_err(|_| StorageError::Context(label))
}

fn context_error(error: ContextError) -> StorageError {
    match error {
        ContextError::Rule(label) => StorageError::Context(label),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextProfileRecord {
    pub scope: ProfileScope,
    pub project_id: String,
    pub scope_id: String,
    pub profile: ContextProfileName,
    pub settings: ProfileSettings,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextProfileDraft<'a> {
    pub scope: ProfileScope,
    pub project_id: &'a str,
    pub scope_id: &'a str,
    pub profile: ContextProfileName,
    pub custom: Option<ProfileSettings>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolvedContextProfile {
    pub project_id: String,
    pub task_id: String,
    pub profile: ContextProfileName,
    pub settings: ProfileSettings,
    pub sources: Vec<ProfileScope>,
}

fn profile_key(scope: ProfileScope, project_id: &str, scope_id: &str) -> (String, String) {
    match scope {
        ProfileScope::Global => (GLOBAL_SCOPE_ID.to_string(), GLOBAL_SCOPE_ID.to_string()),
        _ => (project_id.to_string(), scope_id.to_string()),
    }
}

fn validate_scope(conn: &Connection, draft: &ContextProfileDraft<'_>) -> Result<(), StorageError> {
    match draft.scope {
        ProfileScope::Global => {
            if draft.project_id != GLOBAL_SCOPE_ID || draft.scope_id != GLOBAL_SCOPE_ID {
                return Err(StorageError::Context("context_profile_scope"));
            }
        }
        ProfileScope::Project => {
            if draft.project_id != draft.scope_id {
                return Err(StorageError::Context("context_profile_scope"));
            }
        }
        ProfileScope::Agent => {}
        ProfileScope::Task => {
            load_task(conn, draft.project_id, draft.scope_id)?;
        }
    }
    Ok(())
}

fn load_profile_row(
    conn: &Connection,
    scope: ProfileScope,
    project_id: &str,
    scope_id: &str,
) -> Result<Option<ContextProfileRecord>, StorageError> {
    let (key_project, key_scope) = profile_key(scope, project_id, scope_id);
    let row = conn
        .query_row(
            "SELECT profile, settings, updated_at
             FROM context_profiles
             WHERE scope = ?1 AND project_id = ?2 AND scope_id = ?3",
            params![scope.as_str(), key_project, key_scope],
            |row| {
                let profile: String = row.get(0)?;
                let settings: String = row.get(1)?;
                let updated_at: i64 = row.get(2)?;
                Ok((profile, settings, updated_at))
            },
        )
        .optional()?;
    let Some((profile_text, settings_text, updated_at)) = row else {
        return Ok(None);
    };
    let profile = ContextProfileName::parse(&profile_text)
        .ok_or(StorageError::Context("context_profile_settings"))?;
    let settings: ProfileSettings = serde_json::from_str(&settings_text)
        .map_err(|_| StorageError::Context("context_profile_settings"))?;
    validate_profile_settings(&settings).map_err(context_error)?;
    Ok(Some(ContextProfileRecord {
        scope,
        project_id: key_project,
        scope_id: key_scope,
        profile,
        settings,
        updated_at,
    }))
}

fn redact_profile_payload(
    redactor: &dyn PayloadRedactor,
    scope: ProfileScope,
    project_id: &str,
    scope_id: &str,
    profile: ContextProfileName,
    settings: &ProfileSettings,
) -> Result<(), StorageError> {
    let settings_text = serde_json::to_string(settings)
        .map_err(|_| StorageError::Context("context_profile_settings"))?;
    let raw = json!({
        "scope": scope.as_str(),
        "project_id": project_id,
        "scope_id": scope_id,
        "profile": profile.as_str(),
        "settings": settings_text,
    });
    let redacted = redactor
        .redact(&raw)
        .map_err(|_| StorageError::Context("context_profile_redaction"))?;
    if redacted != raw {
        return Err(StorageError::Context("context_profile_redaction"));
    }
    Ok(())
}

/// Stored settings of the broader scopes already present for the same key
/// chain: `global`, then `project` (`agent` and `task` also see the project
/// row; a task draft has no agent identity and therefore only intersects
/// stored global and project profiles).
fn load_broader_settings(
    conn: &Connection,
    draft: &ContextProfileDraft<'_>,
) -> Result<ProfileSettings, StorageError> {
    let mut current = ProfileSettings::baseline();
    let mut rows: Vec<(ProfileScope, String, String)> = Vec::new();
    match draft.scope {
        ProfileScope::Global => {}
        ProfileScope::Project => {
            rows.push((
                ProfileScope::Global,
                GLOBAL_SCOPE_ID.to_string(),
                GLOBAL_SCOPE_ID.to_string(),
            ));
        }
        ProfileScope::Agent | ProfileScope::Task => {
            rows.push((
                ProfileScope::Global,
                GLOBAL_SCOPE_ID.to_string(),
                GLOBAL_SCOPE_ID.to_string(),
            ));
            rows.push((
                ProfileScope::Project,
                draft.project_id.to_string(),
                draft.project_id.to_string(),
            ));
        }
    }
    for (scope, project, scope_id) in rows {
        if let Some(record) = load_profile_row(conn, scope, &project, &scope_id)? {
            current =
                intersect_profile_settings(&current, &record.settings).map_err(context_error)?;
        }
    }
    Ok(current)
}

impl Database {
    pub fn has_context_profile_schema(&self) -> Result<bool, StorageError> {
        has_context_profile_schema(&self.conn)
    }

    /// Stores or replaces one profile at global, project, agent or task scope
    /// after validating schema, identity tokens, scope keys, profile
    /// settings, narrowing precedence against existing broader scopes and
    /// fail-closed redaction. No task status, version, event or authority is
    /// changed.
    pub fn set_context_profile(
        &mut self,
        draft: ContextProfileDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ContextProfileRecord, StorageError> {
        require_context_profile_schema(&self.conn)?;
        validate_identity_token("context_identity", draft.project_id, MAX_QUOTA_TOKEN_CHARS)?;
        validate_identity_token("context_identity", draft.scope_id, MAX_QUOTA_TOKEN_CHARS)?;
        validate_scope(&self.conn, &draft)?;
        let settings = profile_settings_for(draft.profile, draft.custom).map_err(context_error)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let broader = load_broader_settings(&tx, &draft)?;
        narrow_profile_settings(&broader, &settings).map_err(context_error)?;
        redact_profile_payload(
            redactor,
            draft.scope,
            draft.project_id,
            draft.scope_id,
            draft.profile,
            &settings,
        )?;
        let (key_project, key_scope) = profile_key(draft.scope, draft.project_id, draft.scope_id);
        let settings_text = serde_json::to_string(&settings)
            .map_err(|_| StorageError::Context("context_profile_settings"))?;
        let now = clock.now_unix_seconds();
        tx.execute(
            "INSERT INTO context_profiles (scope, project_id, scope_id, profile, settings, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(scope, project_id, scope_id) DO UPDATE SET
                profile = excluded.profile,
                settings = excluded.settings,
                updated_at = excluded.updated_at",
            params![
                draft.scope.as_str(),
                key_project,
                key_scope,
                draft.profile.as_str(),
                settings_text,
                now
            ],
        )?;
        tx.commit()?;
        Ok(ContextProfileRecord {
            scope: draft.scope,
            project_id: key_project,
            scope_id: key_scope,
            profile: draft.profile,
            settings,
            updated_at: now,
        })
    }

    /// Resolves the effective profile for an existing task by intersecting
    /// the stored global, project, optional agent and task scope rows in the
    /// fixed broad-to-narrow order. Read-only; fails closed on schema 18 or a
    /// missing table, invalid identity or settings, or a missing/mismatched
    /// task.
    pub fn resolve_context_profile(
        &self,
        project_id: &str,
        task_id: &str,
        agent_id: Option<&str>,
    ) -> Result<ResolvedContextProfile, StorageError> {
        require_context_profile_schema(&self.conn)?;
        validate_identity_token("context_identity", project_id, MAX_QUOTA_TOKEN_CHARS)?;
        validate_identity_token("context_identity", task_id, MAX_QUOTA_TOKEN_CHARS)?;
        if let Some(agent) = agent_id {
            validate_identity_token("context_identity", agent, MAX_QUOTA_TOKEN_CHARS)?;
        }
        load_task(&self.conn, project_id, task_id)?;
        resolve_profile_record(&self.conn, project_id, task_id, agent_id)
    }
}

/// Read-only stored profile resolution without schema, identity or task
/// validation; callers validate those first in their own fixed order.
pub(crate) fn resolve_profile_record(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    agent_id: Option<&str>,
) -> Result<ResolvedContextProfile, StorageError> {
    let mut keys: Vec<(ProfileScope, String, String)> = vec![
        (
            ProfileScope::Global,
            GLOBAL_SCOPE_ID.to_string(),
            GLOBAL_SCOPE_ID.to_string(),
        ),
        (
            ProfileScope::Project,
            project_id.to_string(),
            project_id.to_string(),
        ),
    ];
    if let Some(agent) = agent_id {
        keys.push((
            ProfileScope::Agent,
            project_id.to_string(),
            agent.to_string(),
        ));
    }
    keys.push((
        ProfileScope::Task,
        project_id.to_string(),
        task_id.to_string(),
    ));
    let mut entries: Vec<(ProfileScope, ProfileSettings)> = Vec::new();
    let mut sources: Vec<ProfileScope> = Vec::new();
    let mut profile = ContextProfileName::Automatic;
    for (scope, key_project, key_scope) in keys {
        if let Some(record) = load_profile_row(conn, scope, &key_project, &key_scope)? {
            entries.push((scope, record.settings));
            sources.push(scope);
            profile = record.profile;
        }
    }
    let settings = resolve_profile_chain(&entries).map_err(context_error)?;
    Ok(ResolvedContextProfile {
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        profile,
        settings,
        sources,
    })
}
