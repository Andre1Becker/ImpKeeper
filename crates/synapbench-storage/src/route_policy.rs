//! WP06 route-scope policy: durable route-mode/policy/local-only/allowed-
//! provider/pin/paid-fallback settings at global, project, agent and task
//! scope, plus append-only route-selection explanations with a replayable
//! event. All APIs are schema-16 gated, fail closed on schema 15 with
//! `route_policy_schema`, never call a provider or model and never grant
//! authority or spending.

use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use synapbench_core::clock::Clock;
use synapbench_core::event::EventType;
use synapbench_core::quota::{
    FIXED_EXCLUSION_REASONS, MAX_QUOTA_TOKEN_CHARS, MAX_ROUTE_EXPLANATION_EVALUATIONS,
    MAX_ROUTE_SCOPE_STACK, ProjectPolicy, RouteMode, RouteScopeKind,
};
use synapbench_core::redaction::PayloadRedactor;

use crate::db::{Database, insert_event_row_tx, load_task};
use crate::error::StorageError;
use crate::orchestrator::table_exists;

pub const ROUTE_POLICY_SCHEMA_REASON: &str = "route_policy_schema";
pub const MAX_ROUTE_SCOPE_REF_CHARS: usize = 128;
pub const MAX_ROUTE_PROVIDER_LIST: usize = 32;
pub const MAX_ROUTE_PROVIDER_TOKEN_CHARS: usize = 64;
pub const MAX_ROUTE_PIN_TOKEN_CHARS: usize = 128;
pub const MAX_ROUTE_NOTE_CHARS: usize = 256;
pub const MAX_ROUTE_LIST: usize = 256;

const ROUTE_POLICY_TABLES: [&str; 2] = ["route_scope_settings", "route_selection_explanations"];

pub(crate) fn require_route_policy_schema(conn: &Connection) -> Result<(), StorageError> {
    for table in ROUTE_POLICY_TABLES {
        if !table_exists(conn, table)? {
            return Err(StorageError::InvalidInput(
                ROUTE_POLICY_SCHEMA_REASON.into(),
            ));
        }
    }
    Ok(())
}

fn is_token(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

fn validate_token(label: &'static str, value: &str, max_chars: usize) -> Result<(), StorageError> {
    if is_token(value, max_chars) {
        Ok(())
    } else {
        Err(StorageError::RoutePolicy(label))
    }
}

fn scope_rank(scope: RouteScopeKind) -> u8 {
    match scope {
        RouteScopeKind::Global => 0,
        RouteScopeKind::Project => 1,
        RouteScopeKind::Agent => 2,
        RouteScopeKind::Task => 3,
        RouteScopeKind::Request => 4,
    }
}

fn validate_identity(
    project_id: &str,
    scope: RouteScopeKind,
    scope_ref: &str,
) -> Result<(), StorageError> {
    match scope {
        RouteScopeKind::Global => {
            if project_id.is_empty() && scope_ref.is_empty() {
                Ok(())
            } else {
                Err(StorageError::RoutePolicy("route_scope_identity"))
            }
        }
        RouteScopeKind::Request => Err(StorageError::RoutePolicy("route_scope_kind")),
        RouteScopeKind::Project => {
            validate_token(
                "route_scope_identity",
                project_id,
                MAX_ROUTE_SCOPE_REF_CHARS,
            )?;
            validate_token("route_scope_ref", scope_ref, MAX_ROUTE_SCOPE_REF_CHARS)?;
            if project_id != scope_ref {
                return Err(StorageError::RoutePolicy("route_scope_identity"));
            }
            Ok(())
        }
        RouteScopeKind::Agent | RouteScopeKind::Task => {
            validate_token(
                "route_scope_identity",
                project_id,
                MAX_ROUTE_SCOPE_REF_CHARS,
            )?;
            validate_token("route_scope_ref", scope_ref, MAX_ROUTE_SCOPE_REF_CHARS)
        }
    }
}

fn validate_provider_list(list: &[String]) -> Result<Vec<String>, StorageError> {
    if list.len() > MAX_ROUTE_PROVIDER_LIST {
        return Err(StorageError::RoutePolicy("route_scope_providers"));
    }
    let mut seen: Vec<&str> = Vec::with_capacity(list.len());
    for provider in list {
        validate_token(
            "route_scope_providers",
            provider,
            MAX_ROUTE_PROVIDER_TOKEN_CHARS,
        )?;
        if seen.contains(&provider.as_str()) {
            return Err(StorageError::RoutePolicy("route_scope_providers"));
        }
        seen.push(provider.as_str());
    }
    Ok(list.to_vec())
}

fn validate_pin_tokens(
    pinned_provider: Option<&str>,
    pinned_model: Option<&str>,
) -> Result<(Option<String>, Option<String>), StorageError> {
    if let Some(provider) = pinned_provider {
        validate_token("route_scope_pin", provider, MAX_ROUTE_PROVIDER_TOKEN_CHARS)?;
    }
    if let Some(model) = pinned_model {
        validate_token("route_scope_pin", model, MAX_ROUTE_PIN_TOKEN_CHARS)?;
    }
    Ok((
        pinned_provider.map(str::to_string),
        pinned_model.map(str::to_string),
    ))
}

// ---------------------------------------------------------------------------
// Scope settings
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RouteScopeSetting {
    pub project_id: String,
    pub scope: RouteScopeKind,
    pub scope_ref: String,
    pub route_mode: RouteMode,
    pub policy: ProjectPolicy,
    pub local_only: bool,
    pub allowed_providers: Option<Vec<String>>,
    pub pinned_provider: Option<String>,
    pub pinned_model: Option<String>,
    pub paid_fallback_authorized: Option<bool>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteScopeSettingDraft {
    pub project_id: String,
    pub scope: RouteScopeKind,
    pub scope_ref: String,
    pub route_mode: RouteMode,
    pub policy: ProjectPolicy,
    pub local_only: bool,
    pub allowed_providers: Option<Vec<String>>,
    pub pinned_provider: Option<String>,
    pub pinned_model: Option<String>,
    pub paid_fallback_authorized: Option<bool>,
    pub pin_change_approved: bool,
}

struct ValidatedSetting {
    allowed_providers: Option<Vec<String>>,
    pinned_provider: Option<String>,
    pinned_model: Option<String>,
}

fn validate_setting_draft(
    draft: &RouteScopeSettingDraft,
) -> Result<ValidatedSetting, StorageError> {
    validate_identity(&draft.project_id, draft.scope, &draft.scope_ref)?;
    let allowed_providers = draft
        .allowed_providers
        .as_deref()
        .map(validate_provider_list)
        .transpose()?;
    let (pinned_provider, pinned_model) = validate_pin_tokens(
        draft.pinned_provider.as_deref(),
        draft.pinned_model.as_deref(),
    )?;
    Ok(ValidatedSetting {
        allowed_providers,
        pinned_provider,
        pinned_model,
    })
}

/// True when the presented pin configuration differs from the stored one
/// (including setting a new pin or clearing an existing pin).
pub fn route_pin_change_required(
    existing: Option<&RouteScopeSetting>,
    pinned_provider: Option<&str>,
    pinned_model: Option<&str>,
) -> bool {
    let (old_provider, old_model) = existing
        .map(|setting| {
            (
                setting.pinned_provider.as_deref(),
                setting.pinned_model.as_deref(),
            )
        })
        .unwrap_or((None, None));
    old_provider != pinned_provider || old_model != pinned_model
}

const SETTING_SELECT: &str = "SELECT project_id, scope, scope_ref, route_mode, policy, local_only,
        allowed_providers_json, pinned_provider, pinned_model, paid_fallback_authorized, updated_at
    FROM route_scope_settings";

fn setting_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RouteScopeSetting> {
    let invalid = |index: usize, column: &str| {
        rusqlite::Error::InvalidColumnType(index, column.into(), rusqlite::types::Type::Text)
    };
    let scope_text: String = row.get(1)?;
    let mode_text: String = row.get(3)?;
    let policy_text: String = row.get(4)?;
    let local_only: i64 = row.get(5)?;
    let allowed_json: Option<String> = row.get(6)?;
    let paid: Option<i64> = row.get(9)?;
    let scope = RouteScopeKind::from_str(&scope_text).map_err(|_| invalid(1, "scope"))?;
    let route_mode = RouteMode::from_str(&mode_text).map_err(|_| invalid(3, "route_mode"))?;
    let policy = ProjectPolicy::from_str(&policy_text).map_err(|_| invalid(4, "policy"))?;
    let allowed_providers = allowed_json
        .as_deref()
        .map(serde_json::from_str::<Vec<String>>)
        .transpose()
        .map_err(|_| invalid(6, "allowed_providers_json"))?;
    Ok(RouteScopeSetting {
        project_id: row.get(0)?,
        scope,
        scope_ref: row.get(2)?,
        route_mode,
        policy,
        local_only: local_only != 0,
        allowed_providers,
        pinned_provider: row.get(7)?,
        pinned_model: row.get(8)?,
        paid_fallback_authorized: paid.map(|value| value != 0),
        updated_at: row.get(10)?,
    })
}

fn load_setting(
    conn: &Connection,
    project_id: &str,
    scope: RouteScopeKind,
    scope_ref: &str,
) -> Result<Option<RouteScopeSetting>, StorageError> {
    conn.query_row(
        &format!("{SETTING_SELECT} WHERE project_id = ?1 AND scope = ?2 AND scope_ref = ?3"),
        params![project_id, scope.as_str(), scope_ref],
        setting_from_row,
    )
    .optional()
    .map_err(StorageError::from)
}

impl Database {
    /// Explicit schema gate for the route-scope policy tables. Fails closed
    /// with `InvalidInput("route_policy_schema")` before migration 0016.
    pub fn ensure_route_policy_schema(&self) -> Result<(), StorageError> {
        require_route_policy_schema(&self.conn)
    }

    /// Read-only schema probe used by previous-schema-compatible callers that
    /// keep their pre-migration behavior when the route-policy tables are
    /// absent.
    pub fn has_route_policy_schema(&self) -> Result<bool, StorageError> {
        let settings = table_exists(&self.conn, "route_scope_settings")?;
        let explanations = table_exists(&self.conn, "route_selection_explanations")?;
        match (settings, explanations) {
            (false, false) => Ok(false),
            (true, true) => Ok(true),
            _ => Err(StorageError::InvalidInput(
                ROUTE_POLICY_SCHEMA_REASON.into(),
            )),
        }
    }

    /// Field validation without any write, used by the trusted-host approval
    /// boundary before it consumes a one-time approval.
    pub fn validate_route_scope_setting_input(
        &self,
        draft: &RouteScopeSettingDraft,
    ) -> Result<(), StorageError> {
        require_route_policy_schema(&self.conn)?;
        validate_setting_draft(draft).map(|_| ())
    }

    pub fn route_scope_setting(
        &self,
        project_id: &str,
        scope: RouteScopeKind,
        scope_ref: &str,
    ) -> Result<Option<RouteScopeSetting>, StorageError> {
        require_route_policy_schema(&self.conn)?;
        validate_identity(project_id, scope, scope_ref)?;
        load_setting(&self.conn, project_id, scope, scope_ref)
    }

    pub fn set_route_scope_setting(
        &mut self,
        draft: &RouteScopeSettingDraft,
        clock: &dyn Clock,
    ) -> Result<RouteScopeSetting, StorageError> {
        require_route_policy_schema(&self.conn)?;
        let validated = validate_setting_draft(draft)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = load_setting(&tx, &draft.project_id, draft.scope, &draft.scope_ref)?;
        if route_pin_change_required(
            existing.as_ref(),
            validated.pinned_provider.as_deref(),
            validated.pinned_model.as_deref(),
        ) && !draft.pin_change_approved
        {
            return Err(StorageError::RoutePolicy("pin_approval_required"));
        }
        let allowed_json = validated
            .allowed_providers
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        tx.execute(
            "INSERT INTO route_scope_settings
                (project_id, scope, scope_ref, route_mode, policy, local_only,
                 allowed_providers_json, pinned_provider, pinned_model,
                 paid_fallback_authorized, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(project_id, scope, scope_ref) DO UPDATE SET
                route_mode = excluded.route_mode,
                policy = excluded.policy,
                local_only = excluded.local_only,
                allowed_providers_json = excluded.allowed_providers_json,
                pinned_provider = excluded.pinned_provider,
                pinned_model = excluded.pinned_model,
                paid_fallback_authorized = excluded.paid_fallback_authorized,
                updated_at = excluded.updated_at",
            params![
                draft.project_id,
                draft.scope.as_str(),
                draft.scope_ref,
                draft.route_mode.as_str(),
                draft.policy.as_str(),
                i64::from(draft.local_only),
                allowed_json,
                validated.pinned_provider,
                validated.pinned_model,
                draft.paid_fallback_authorized.map(i64::from),
                now
            ],
        )?;
        tx.commit()?;
        Ok(RouteScopeSetting {
            project_id: draft.project_id.clone(),
            scope: draft.scope,
            scope_ref: draft.scope_ref.clone(),
            route_mode: draft.route_mode,
            policy: draft.policy,
            local_only: draft.local_only,
            allowed_providers: validated.allowed_providers,
            pinned_provider: validated.pinned_provider,
            pinned_model: validated.pinned_model,
            paid_fallback_authorized: draft.paid_fallback_authorized,
            updated_at: now,
        })
    }

    /// Removes one stored scope setting. Clearing an existing pin is a pin
    /// change and requires `pin_change_approved`. Idempotent when absent.
    pub fn clear_route_scope_setting(
        &mut self,
        project_id: &str,
        scope: RouteScopeKind,
        scope_ref: &str,
        pin_change_approved: bool,
        _clock: &dyn Clock,
    ) -> Result<Option<RouteScopeSetting>, StorageError> {
        require_route_policy_schema(&self.conn)?;
        validate_identity(project_id, scope, scope_ref)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = load_setting(&tx, project_id, scope, scope_ref)?;
        let Some(existing) = existing else {
            return Ok(None);
        };
        if route_pin_change_required(Some(&existing), None, None) && !pin_change_approved {
            return Err(StorageError::RoutePolicy("pin_approval_required"));
        }
        tx.execute(
            "DELETE FROM route_scope_settings
             WHERE project_id = ?1 AND scope = ?2 AND scope_ref = ?3",
            params![project_id, scope.as_str(), scope_ref],
        )?;
        tx.commit()?;
        Ok(Some(existing))
    }

    pub fn list_route_scope_settings(
        &self,
        project_id: &str,
    ) -> Result<Vec<RouteScopeSetting>, StorageError> {
        require_route_policy_schema(&self.conn)?;
        if !project_id.is_empty() {
            validate_token(
                "route_scope_identity",
                project_id,
                MAX_ROUTE_SCOPE_REF_CHARS,
            )?;
        }
        let mut stmt = self.conn.prepare(&format!(
            "{SETTING_SELECT}
             WHERE project_id = ?1
             ORDER BY scope ASC, scope_ref ASC
             LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![project_id, MAX_ROUTE_LIST as i64], setting_from_row)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }

    /// Bounded read-only listing for the product API: the stored settings of
    /// one project in ascending `scope`/`scope_ref` order, at most
    /// `MAX_ROUTE_LIST` rows, plus a truncation flag derived by fetching one
    /// extra row. The project id must be a non-empty token.
    pub fn list_route_scope_settings_bounded(
        &self,
        project_id: &str,
    ) -> Result<(Vec<RouteScopeSetting>, bool), StorageError> {
        require_route_policy_schema(&self.conn)?;
        validate_token(
            "route_scope_identity",
            project_id,
            MAX_ROUTE_SCOPE_REF_CHARS,
        )?;
        let mut stmt = self.conn.prepare(&format!(
            "{SETTING_SELECT}
             WHERE project_id = ?1
             ORDER BY scope ASC, scope_ref ASC
             LIMIT ?2"
        ))?;
        let rows = stmt.query_map(
            params![project_id, MAX_ROUTE_LIST as i64 + 1],
            setting_from_row,
        )?;
        let mut settings = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)?;
        let truncated = settings.len() > MAX_ROUTE_LIST;
        if truncated {
            settings.truncate(MAX_ROUTE_LIST);
        }
        Ok((settings, truncated))
    }
}

// ---------------------------------------------------------------------------
// Route-selection explanations
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteScopeStackEntry {
    pub scope: RouteScopeKind,
    pub scope_ref: String,
    pub route_mode: RouteMode,
    pub policy: ProjectPolicy,
    pub local_only: bool,
    pub allowed_providers: Option<Vec<String>>,
    pub pinned_provider: Option<String>,
    pub pinned_model: Option<String>,
    pub paid_fallback_authorized: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteSettingSources {
    pub route_mode: RouteScopeKind,
    pub policy: RouteScopeKind,
    pub local_only: RouteScopeKind,
    pub allowed_providers: RouteScopeKind,
    pub pinned_provider: Option<RouteScopeKind>,
    pub pinned_model: Option<RouteScopeKind>,
    pub paid_fallback_authorized: RouteScopeKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveRoutePolicy {
    pub route_mode: RouteMode,
    pub policy: ProjectPolicy,
    pub local_only: bool,
    pub allowed_providers: Vec<String>,
    pub pinned_provider: Option<String>,
    pub pinned_model: Option<String>,
    pub paid_fallback_authorized: bool,
    pub sources: RouteSettingSources,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteExplanationEvaluation {
    pub provider: String,
    pub account_id: String,
    pub model: String,
    pub eligible: bool,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RouteExplanation {
    pub project_id: String,
    pub task_id: String,
    pub seq: u32,
    pub stack: Vec<RouteScopeStackEntry>,
    pub effective: EffectiveRoutePolicy,
    pub selected_provider: Option<String>,
    pub selected_model: Option<String>,
    pub selected_effort: Option<String>,
    pub evaluations: Vec<RouteExplanationEvaluation>,
    pub note: String,
    pub recorded_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteScopeStackEntryInput {
    pub scope: RouteScopeKind,
    pub scope_ref: String,
    pub route_mode: RouteMode,
    pub policy: ProjectPolicy,
    pub local_only: bool,
    pub allowed_providers: Option<Vec<String>>,
    pub pinned_provider: Option<String>,
    pub pinned_model: Option<String>,
    pub paid_fallback_authorized: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveRoutePolicyInput {
    pub route_mode: RouteMode,
    pub policy: ProjectPolicy,
    pub local_only: bool,
    pub allowed_providers: Vec<String>,
    pub pinned_provider: Option<String>,
    pub pinned_model: Option<String>,
    pub paid_fallback_authorized: bool,
    pub sources: RouteSettingSources,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteExplanationEvaluationInput {
    pub provider: String,
    pub account_id: String,
    pub model: String,
    pub eligible: bool,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteExplanationDraft {
    pub project_id: String,
    pub task_id: String,
    pub stack: Vec<RouteScopeStackEntryInput>,
    pub effective: EffectiveRoutePolicyInput,
    pub selected_provider: Option<String>,
    pub selected_model: Option<String>,
    pub selected_effort: Option<String>,
    pub evaluations: Vec<RouteExplanationEvaluationInput>,
    pub note: String,
}

fn validate_note(value: &str) -> Result<(), StorageError> {
    if value.is_empty()
        || value.chars().count() > MAX_ROUTE_NOTE_CHARS
        || value.chars().any(char::is_control)
    {
        return Err(StorageError::RoutePolicy("route_explanation_note"));
    }
    Ok(())
}

fn redact_note(redactor: &dyn PayloadRedactor, value: &str) -> Result<String, StorageError> {
    let redacted = redactor
        .redact(&Value::String(value.to_string()))
        .map_err(|_| StorageError::RoutePolicy("route_explanation_redaction"))?;
    redacted
        .as_str()
        .map(str::to_string)
        .ok_or(StorageError::RoutePolicy("route_explanation_redaction"))
}

fn redact_explanation_unchanged(
    redactor: &dyn PayloadRedactor,
    value: &Value,
) -> Result<Value, StorageError> {
    let redacted = redactor
        .redact(value)
        .map_err(|_| StorageError::RoutePolicy("route_explanation_redaction"))?;
    if &redacted != value {
        return Err(StorageError::RoutePolicy("route_explanation_redaction"));
    }
    Ok(redacted)
}

struct ValidatedExplanation {
    stack: Vec<RouteScopeStackEntry>,
    effective: EffectiveRoutePolicy,
    evaluations: Vec<RouteExplanationEvaluation>,
    note: String,
}

fn validate_explanation(
    draft: &RouteExplanationDraft,
    redactor: &dyn PayloadRedactor,
) -> Result<ValidatedExplanation, StorageError> {
    validate_token(
        "route_explanation_identity",
        &draft.project_id,
        MAX_ROUTE_SCOPE_REF_CHARS,
    )?;
    validate_token(
        "route_explanation_identity",
        &draft.task_id,
        MAX_ROUTE_SCOPE_REF_CHARS,
    )?;
    if draft.stack.is_empty() || draft.stack.len() > MAX_ROUTE_SCOPE_STACK {
        return Err(StorageError::RoutePolicy("route_explanation_stack"));
    }
    let mut present: Vec<RouteScopeKind> = Vec::with_capacity(draft.stack.len());
    let mut last_rank: Option<u8> = None;
    let mut stack: Vec<RouteScopeStackEntry> = Vec::with_capacity(draft.stack.len());
    for entry in &draft.stack {
        let rank = scope_rank(entry.scope);
        if let Some(previous) = last_rank
            && rank <= previous
        {
            return Err(StorageError::RoutePolicy("route_explanation_stack"));
        }
        last_rank = Some(rank);
        match entry.scope {
            RouteScopeKind::Global => {
                if !entry.scope_ref.is_empty() {
                    return Err(StorageError::RoutePolicy("route_explanation_stack"));
                }
            }
            RouteScopeKind::Project => {
                if entry.scope_ref != draft.project_id {
                    return Err(StorageError::RoutePolicy("route_explanation_stack"));
                }
            }
            RouteScopeKind::Agent | RouteScopeKind::Task => {
                validate_token(
                    "route_explanation_stack",
                    &entry.scope_ref,
                    MAX_ROUTE_SCOPE_REF_CHARS,
                )?;
            }
            RouteScopeKind::Request => {
                if !entry.scope_ref.is_empty() {
                    return Err(StorageError::RoutePolicy("route_explanation_stack"));
                }
            }
        }
        let allowed_providers = entry
            .allowed_providers
            .as_deref()
            .map(validate_provider_list)
            .transpose()
            .map_err(|_| StorageError::RoutePolicy("route_explanation_stack"))?;
        let (pinned_provider, pinned_model) = validate_pin_tokens(
            entry.pinned_provider.as_deref(),
            entry.pinned_model.as_deref(),
        )
        .map_err(|_| StorageError::RoutePolicy("route_explanation_stack"))?;
        present.push(entry.scope);
        stack.push(RouteScopeStackEntry {
            scope: entry.scope,
            scope_ref: entry.scope_ref.clone(),
            route_mode: entry.route_mode,
            policy: entry.policy,
            local_only: entry.local_only,
            allowed_providers,
            pinned_provider,
            pinned_model,
            paid_fallback_authorized: entry.paid_fallback_authorized,
        });
    }
    if present.last() != Some(&RouteScopeKind::Request) {
        return Err(StorageError::RoutePolicy("route_explanation_stack"));
    }

    let effective_allowed = validate_provider_list(&draft.effective.allowed_providers)
        .map_err(|_| StorageError::RoutePolicy("route_explanation_effective"))?;
    let (effective_provider_pin, effective_model_pin) = validate_pin_tokens(
        draft.effective.pinned_provider.as_deref(),
        draft.effective.pinned_model.as_deref(),
    )
    .map_err(|_| StorageError::RoutePolicy("route_explanation_effective"))?;
    let sources = draft.effective.sources;
    let require_source = |scope: RouteScopeKind| -> Result<(), StorageError> {
        if present.contains(&scope) {
            Ok(())
        } else {
            Err(StorageError::RoutePolicy("route_explanation_sources"))
        }
    };
    require_source(sources.route_mode)?;
    require_source(sources.policy)?;
    require_source(sources.local_only)?;
    require_source(sources.allowed_providers)?;
    require_source(sources.paid_fallback_authorized)?;
    match (&effective_provider_pin, sources.pinned_provider) {
        (Some(_), Some(scope)) => require_source(scope)?,
        (None, None) => {}
        _ => return Err(StorageError::RoutePolicy("route_explanation_sources")),
    }
    match (&effective_model_pin, sources.pinned_model) {
        (Some(_), Some(scope)) => require_source(scope)?,
        (None, None) => {}
        _ => return Err(StorageError::RoutePolicy("route_explanation_sources")),
    }
    let effective = EffectiveRoutePolicy {
        route_mode: draft.effective.route_mode,
        policy: draft.effective.policy,
        local_only: draft.effective.local_only,
        allowed_providers: effective_allowed,
        pinned_provider: effective_provider_pin,
        pinned_model: effective_model_pin,
        paid_fallback_authorized: draft.effective.paid_fallback_authorized,
        sources,
    };

    match (&draft.selected_provider, &draft.selected_model) {
        (None, None) => {
            if draft.selected_effort.is_some() {
                return Err(StorageError::RoutePolicy("route_explanation_selection"));
            }
        }
        (Some(provider), Some(model)) => {
            validate_token(
                "route_explanation_selection",
                provider,
                MAX_QUOTA_TOKEN_CHARS,
            )?;
            validate_token("route_explanation_selection", model, MAX_QUOTA_TOKEN_CHARS)?;
            if let Some(effort) = draft.selected_effort.as_deref() {
                validate_token("route_explanation_selection", effort, MAX_QUOTA_TOKEN_CHARS)?;
            }
        }
        _ => return Err(StorageError::RoutePolicy("route_explanation_selection")),
    }

    if draft.evaluations.len() > MAX_ROUTE_EXPLANATION_EVALUATIONS {
        return Err(StorageError::RoutePolicy("route_explanation_evaluations"));
    }
    let mut evaluations: Vec<RouteExplanationEvaluation> =
        Vec::with_capacity(draft.evaluations.len());
    for evaluation in &draft.evaluations {
        validate_token(
            "route_explanation_evaluations",
            &evaluation.provider,
            MAX_QUOTA_TOKEN_CHARS,
        )?;
        validate_token(
            "route_explanation_evaluations",
            &evaluation.account_id,
            MAX_QUOTA_TOKEN_CHARS,
        )?;
        validate_token(
            "route_explanation_evaluations",
            &evaluation.model,
            MAX_QUOTA_TOKEN_CHARS,
        )?;
        if evaluation.eligible != evaluation.reasons.is_empty() {
            return Err(StorageError::RoutePolicy("route_explanation_evaluations"));
        }
        let mut last_reason: Option<usize> = None;
        for reason in &evaluation.reasons {
            let Some(index) = FIXED_EXCLUSION_REASONS
                .iter()
                .position(|candidate| candidate == reason)
            else {
                return Err(StorageError::RoutePolicy("route_explanation_evaluations"));
            };
            if let Some(previous) = last_reason
                && index <= previous
            {
                return Err(StorageError::RoutePolicy("route_explanation_evaluations"));
            }
            last_reason = Some(index);
        }
        evaluations.push(RouteExplanationEvaluation {
            provider: evaluation.provider.clone(),
            account_id: evaluation.account_id.clone(),
            model: evaluation.model.clone(),
            eligible: evaluation.eligible,
            reasons: evaluation.reasons.clone(),
        });
    }
    match (&draft.selected_provider, &draft.selected_model) {
        (Some(provider), Some(model)) => {
            let found = evaluations.iter().any(|evaluation| {
                evaluation.eligible
                    && evaluation.provider == *provider
                    && evaluation.model == *model
            });
            if !found {
                return Err(StorageError::RoutePolicy("route_explanation_selection"));
            }
        }
        _ => {
            if evaluations.iter().any(|evaluation| evaluation.eligible) {
                return Err(StorageError::RoutePolicy("route_explanation_evaluations"));
            }
        }
    }

    validate_note(&draft.note)?;
    let note = redact_note(redactor, &draft.note)?;
    validate_note(&note).map_err(|_| StorageError::RoutePolicy("route_explanation_redaction"))?;
    Ok(ValidatedExplanation {
        stack,
        effective,
        evaluations,
        note,
    })
}

fn build_explanation_payload(
    seq: i64,
    draft: &RouteExplanationDraft,
    validated: &ValidatedExplanation,
    now: i64,
    redactor: &dyn PayloadRedactor,
) -> Result<Value, StorageError> {
    let payload = json!({
        "seq": seq,
        "project_id": draft.project_id,
        "task_id": draft.task_id,
        "scope_stack": validated.stack,
        "effective": validated.effective,
        "selected_provider": draft.selected_provider,
        "selected_model": draft.selected_model,
        "selected_effort": draft.selected_effort,
        "evaluations": validated.evaluations,
        "note": validated.note,
        "recorded_at": now,
    });
    redact_explanation_unchanged(redactor, &payload)
}

const EXPLANATION_SELECT: &str = "SELECT project_id, task_id, seq, stack_json, effective_json,
        selected_provider, selected_model, selected_effort, evaluations_json, note, recorded_at
    FROM route_selection_explanations";

fn explanation_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RouteExplanation> {
    let invalid = |index: usize, column: &str| {
        rusqlite::Error::InvalidColumnType(index, column.into(), rusqlite::types::Type::Text)
    };
    let stack_json: String = row.get(3)?;
    let effective_json: String = row.get(4)?;
    let evaluations_json: String = row.get(8)?;
    let stack: Vec<RouteScopeStackEntry> =
        serde_json::from_str(&stack_json).map_err(|_| invalid(3, "stack_json"))?;
    let effective: EffectiveRoutePolicy =
        serde_json::from_str(&effective_json).map_err(|_| invalid(4, "effective_json"))?;
    let evaluations: Vec<RouteExplanationEvaluation> =
        serde_json::from_str(&evaluations_json).map_err(|_| invalid(8, "evaluations_json"))?;
    Ok(RouteExplanation {
        project_id: row.get(0)?,
        task_id: row.get(1)?,
        seq: row.get(2)?,
        stack,
        effective,
        selected_provider: row.get(5)?,
        selected_model: row.get(6)?,
        selected_effort: row.get(7)?,
        evaluations,
        note: row.get(9)?,
        recorded_at: row.get(10)?,
    })
}

impl Database {
    /// Appends one durable route-selection explanation and one
    /// `route_selection_explained` event. Changes no task status, version,
    /// lease, approval, grant, budget or authority; invokes no provider or
    /// model.
    pub fn record_route_selection_explanation(
        &mut self,
        draft: &RouteExplanationDraft,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<RouteExplanation, StorageError> {
        require_route_policy_schema(&self.conn)?;
        let validated = validate_explanation(draft, redactor)?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let task = load_task(&tx, &draft.project_id, &draft.task_id)?;
        let seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM route_selection_explanations
             WHERE project_id = ?1 AND task_id = ?2",
            params![draft.project_id, draft.task_id],
            |row| row.get(0),
        )?;
        let redacted = build_explanation_payload(seq, draft, &validated, now, redactor)?;
        let note = redacted["note"]
            .as_str()
            .ok_or(StorageError::RoutePolicy("route_explanation_redaction"))?;
        tx.execute(
            "INSERT INTO route_selection_explanations
                (project_id, task_id, seq, stack_json, effective_json,
                 selected_provider, selected_model, selected_effort,
                 evaluations_json, note, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                draft.project_id,
                draft.task_id,
                seq,
                serde_json::to_string(&redacted["scope_stack"])?,
                serde_json::to_string(&redacted["effective"])?,
                draft.selected_provider,
                draft.selected_model,
                draft.selected_effort,
                serde_json::to_string(&redacted["evaluations"])?,
                note,
                now
            ],
        )?;
        let payload_json = serde_json::to_string(&redacted)?;
        insert_event_row_tx(
            &tx,
            &draft.project_id,
            &draft.task_id,
            EventType::RouteSelectionExplained,
            redacted.clone(),
            &payload_json,
            task.version,
            now,
        )?;
        tx.commit()?;
        Ok(RouteExplanation {
            project_id: draft.project_id.clone(),
            task_id: draft.task_id.clone(),
            seq: seq as u32,
            stack: validated.stack,
            effective: validated.effective,
            selected_provider: draft.selected_provider.clone(),
            selected_model: draft.selected_model.clone(),
            selected_effort: draft.selected_effort.clone(),
            evaluations: validated.evaluations,
            note: note.to_string(),
            recorded_at: now,
        })
    }

    pub fn list_route_selection_explanations(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<RouteExplanation>, StorageError> {
        require_route_policy_schema(&self.conn)?;
        load_task(&self.conn, project_id, task_id)?;
        let mut stmt = self.conn.prepare(&format!(
            "{EXPLANATION_SELECT}
             WHERE project_id = ?1 AND task_id = ?2
             ORDER BY seq ASC
             LIMIT ?3"
        ))?;
        let rows = stmt.query_map(
            params![project_id, task_id, MAX_ROUTE_LIST as i64],
            explanation_from_row,
        )?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }
}
