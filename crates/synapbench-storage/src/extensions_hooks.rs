//! WP09 slice 4 (hooks and agent templates): declarative restriction-only
//! hooks, their deterministic fixture evaluation and history, strict reusable
//! agent template registration and descriptor-only instantiation.
//!
//! Every call is an explicit trusted-host call, is schema-29 gated and is
//! keyed by the calling project. Hooks never expand authority and templates
//! never create tasks, workers, attempts or delegation slots.

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_extensions::{
    AgentTemplateDefinition, Availability, HookActionKind, HookDefinition, HookEventKind,
    HookOutcome, InstallState, ScopeContext, aggregate_hook_decision, canonical_json,
    content_sha256, evaluate_hook, hook_entry_point, instantiate_descriptor, is_host_token,
    is_name_token, matches_hook_event, parse_agent_template, parse_hook_definition,
    resolve_availability,
};

use crate::db::Database;
use crate::error::StorageError;
use crate::extensions::{
    AuditEntry, ExtensionKey, InstallRow, ext_error, insert_audit, install_active_for,
    install_rules, limit_ok, load_install_by_seq, load_review, payload_error, redact_unchanged,
    refuse, require_extension_schema, require_install, validate_actor, validate_key,
    validate_project,
};

const MAX_HOOK_EVENT_REF_CHARS: usize = 128;

// ---------------------------------------------------------------------------
// Hooks: requests, records and outcomes
// ---------------------------------------------------------------------------

pub struct ExtensionHookRegisterRequest<'a> {
    pub project_id: &'a str,
    pub key: ExtensionKey<'a>,
    pub actor: &'a str,
    /// Raw strict hook definition JSON text.
    pub definition_json: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionHookRecord {
    pub hook_seq: i64,
    pub project_id: String,
    pub install_seq: i64,
    pub extension_id: String,
    pub version: String,
    pub hook_id: String,
    pub definition: HookDefinition,
    pub registered_by: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionHookRegisterOutcome {
    pub record: ExtensionHookRecord,
    pub unchanged: bool,
}

pub struct ExtensionHookDispatchRequest<'a> {
    pub project_id: &'a str,
    pub actor: &'a str,
    pub event_kind: &'a str,
    pub event_ref: &'a str,
    pub origin: &'a str,
    pub idempotency_key: &'a str,
    pub tool_name: Option<&'a str>,
    pub task_id: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionHookEvaluationRecord {
    pub hook_seq: i64,
    pub hook_id: String,
    pub outcome: String,
    pub reason: String,
    pub action: String,
    pub duration_ms: u32,
    pub recorded: bool,
    pub invocation_seq: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionHookDispatchOutcome {
    /// Aggregate decision: `denied`, `approval_required` or `allowed`.
    pub decision: String,
    pub reason: String,
    pub evaluations: Vec<ExtensionHookEvaluationRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionHookInvocationRecord {
    pub invocation_seq: i64,
    pub hook_seq: i64,
    pub project_id: String,
    pub hook_id: String,
    pub event_kind: String,
    pub event_ref: String,
    pub idempotency_key: String,
    pub origin: String,
    pub outcome: String,
    pub reason: String,
    pub action: String,
    pub duration_ms: u32,
    pub actor: String,
    pub created_at: i64,
}

type RawHookRow = (
    i64,
    String,
    i64,
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    String,
    String,
    String,
    i64,
    i64,
);

const HOOK_SELECT: &str = "SELECT hook_seq, project_id, install_seq, install_scope, extension_id, \
    version, hook_id, definition_json, definition_digest, priority, mode, events_json, \
    registered_by, created_at, updated_at FROM extension_hooks";

fn raw_hook(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawHookRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
        row.get(10)?,
        row.get(11)?,
        row.get(12)?,
        row.get(13)?,
        row.get(14)?,
    ))
}

fn decode_hook_row(
    conn: &Connection,
    raw: RawHookRow,
) -> Result<ExtensionHookRecord, StorageError> {
    let (hook_seq, project_id, install_seq, _scope, extension_id, version, hook_id) =
        (raw.0, raw.1, raw.2, raw.3, raw.4, raw.5, raw.6);
    let (definition_json, definition_digest, priority, mode, events_json) =
        (raw.7, raw.8, raw.9, raw.10, raw.11);
    let (registered_by, created_at, updated_at) = (raw.12, raw.13, raw.14);
    let install = load_install_by_seq(conn, &project_id, install_seq)?.ok_or_else(payload_error)?;
    if install.record.extension_id != extension_id || install.record.version != version {
        return Err(payload_error());
    }
    let definition = parse_hook_definition(&definition_json, &install.record.manifest)
        .map_err(|_| payload_error())?;
    let events: Vec<&str> = definition
        .events
        .iter()
        .map(|event| event.as_str())
        .collect();
    if definition.hook_id != hook_id
        || content_sha256(definition_json.as_bytes()) != definition_digest
        || i64::from(definition.priority) != priority
        || definition.mode.as_str() != mode
        || canonical_json(&json!(events)) != events_json
        || !is_name_token(&registered_by)
    {
        return Err(payload_error());
    }
    Ok(ExtensionHookRecord {
        hook_seq,
        project_id,
        install_seq,
        extension_id,
        version,
        hook_id,
        definition,
        registered_by,
        created_at,
        updated_at,
    })
}

fn load_hook_row(
    conn: &Connection,
    project_id: &str,
    hook_id: &str,
) -> Result<Option<RawHookRow>, StorageError> {
    Ok(conn
        .query_row(
            &format!("{HOOK_SELECT} WHERE project_id = ?1 AND hook_id = ?2"),
            params![project_id, hook_id],
            raw_hook,
        )
        .optional()?)
}

fn all_hook_rows(conn: &Connection, project_id: &str) -> Result<Vec<RawHookRow>, StorageError> {
    let mut stmt = conn.prepare(&format!(
        "{HOOK_SELECT} WHERE project_id = ?1 ORDER BY priority DESC, hook_seq ASC"
    ))?;
    let raws = stmt
        .query_map(params![project_id], raw_hook)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(raws)
}

fn canonical_hook_definition(
    definition_json: &str,
    manifest: &synapbench_extensions::Manifest,
) -> Result<(HookDefinition, String), ExtensionErrorView> {
    let definition = parse_hook_definition(definition_json, manifest)
        .map_err(|error| ExtensionErrorView(error.label()))?;
    let value: Value = serde_json::from_str(definition_json)
        .map_err(|_| ExtensionErrorView("extension_hook_parse"))?;
    let canonical = canonical_json(&value);
    let reparsed = parse_hook_definition(&canonical, manifest)
        .map_err(|_| ExtensionErrorView("extension_hook_parse"))?;
    if reparsed != definition {
        return Err(ExtensionErrorView("extension_hook_parse"));
    }
    Ok((definition, canonical))
}

struct ExtensionErrorView(&'static str);

fn canonical_template_definition(
    definition_json: &str,
    manifest: &synapbench_extensions::Manifest,
    redactor: &dyn PayloadRedactor,
) -> Result<(AgentTemplateDefinition, String), ExtensionErrorView> {
    let definition = parse_agent_template(definition_json, manifest)
        .map_err(|error| ExtensionErrorView(error.label()))?;
    let value: Value = serde_json::from_str(definition_json)
        .map_err(|_| ExtensionErrorView("extension_template_parse"))?;
    let redacted = redactor
        .redact(&value)
        .map_err(|_| ExtensionErrorView("extension_redaction"))?;
    let canonical = canonical_json(&redacted);
    let reparsed = parse_agent_template(&canonical, manifest)
        .map_err(|_| ExtensionErrorView("extension_redaction"))?;
    // Identity and token fields must never change under redaction; only the
    // free-text fields (objectives, instructions, acceptance) may.
    let identity_unchanged = reparsed.template_id == definition.template_id
        && reparsed.role == definition.role
        && reparsed.routing == definition.routing
        && reparsed.effort == definition.effort
        && reparsed.skills == definition.skills
        && reparsed.tools == definition.tools
        && reparsed.permissions == definition.permissions
        && reparsed.context == definition.context
        && reparsed.resource_limits == definition.resource_limits
        && reparsed.delegation == definition.delegation
        && reparsed.output == definition.output
        && reparsed.verification == definition.verification
        && reparsed.objectives.len() == definition.objectives.len()
        && reparsed.acceptance.len() == definition.acceptance.len();
    if !identity_unchanged {
        return Err(ExtensionErrorView("extension_redaction"));
    }
    Ok((reparsed, canonical))
}

impl Database {
    /// Registers a project-scoped hook definition bound to an active, reviewed
    /// `hook` install. An identical canonical definition is idempotent.
    pub fn register_extension_hook(
        &mut self,
        request: &ExtensionHookRegisterRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionHookRegisterOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_actor(request.actor)?;
        validate_key(&request.key)?;
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "actor": request.actor,
                "extension_id": request.key.extension_id,
                "version": request.key.version,
                "install_scope": request.key.scope.as_str(),
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let project_id = request.project_id;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let install = require_install(&tx, project_id, &request.key)?;
        let refusal = |tx: Transaction<'_>, label: &'static str| {
            refuse::<ExtensionHookRegisterOutcome>(
                tx,
                project_id,
                &install.record,
                None,
                request.actor,
                now,
                label,
            )
        };
        if install.record.state == InstallState::Disabled {
            return refusal(tx, "extension_install_disabled");
        }
        let manifest = &install.record.manifest;
        if hook_entry_point(manifest).is_none() {
            return refusal(tx, "extension_executable_unsupported");
        }
        match load_review(&tx, project_id, &install)? {
            Some(review) if review.permission_digest == install.record.permission_digest => {}
            _ => return refusal(tx, "extension_permission_unreviewed"),
        }
        let context = ScopeContext::project(project_id);
        if !install_active_for(&tx, project_id, install.install_seq, &context)? {
            return refusal(tx, "extension_not_active");
        }
        let (definition, canonical) =
            match canonical_hook_definition(request.definition_json, manifest) {
                Ok(pair) => pair,
                Err(error) => return refusal(tx, error.0),
            };
        let definition_value: Value =
            serde_json::from_str(&canonical).map_err(|_| payload_error())?;
        let payload = json!({
            "project_id": project_id,
            "actor": request.actor,
            "extension_id": request.key.extension_id,
            "version": request.key.version,
            "hook_id": definition.hook_id,
            "definition": definition_value,
        });
        if redact_unchanged(redactor, &payload, "extension_redaction").is_err() {
            return refusal(tx, "extension_redaction");
        }
        let digest = content_sha256(canonical.as_bytes());
        let events_json = canonical_json(&json!(
            definition
                .events
                .iter()
                .map(|event| event.as_str())
                .collect::<Vec<_>>()
        ));
        let existing = load_hook_row(&tx, project_id, &definition.hook_id)?;
        if let Some(raw) = existing {
            let record = decode_hook_row(&tx, raw)?;
            let stored_json = hook_definition_text(&tx, record.hook_seq)?;
            if record.install_seq == install.install_seq && stored_json == canonical {
                tx.commit()?;
                return Ok(ExtensionHookRegisterOutcome {
                    record,
                    unchanged: true,
                });
            }
            tx.execute(
                "UPDATE extension_hooks
                 SET install_seq = ?1, install_scope = ?2, extension_id = ?3, version = ?4,
                     definition_json = ?5, definition_digest = ?6, priority = ?7, mode = ?8,
                     events_json = ?9, registered_by = ?10, updated_at = ?11
                 WHERE hook_seq = ?12",
                params![
                    install.install_seq,
                    install.record.install_scope.as_str(),
                    install.record.extension_id,
                    install.record.version,
                    canonical,
                    digest,
                    i64::from(definition.priority),
                    definition.mode.as_str(),
                    events_json,
                    request.actor,
                    now,
                    record.hook_seq
                ],
            )?;
            insert_audit(
                &tx,
                &AuditEntry {
                    project_id,
                    install_scope: install.record.install_scope,
                    extension_id: &install.record.extension_id,
                    version: &install.record.version,
                    decision: "hook_register",
                    reason: "updated",
                    scope_kind: "",
                    scope_id: "",
                    actor: request.actor,
                    now,
                },
            )?;
            let raw =
                load_hook_row(&tx, project_id, &definition.hook_id)?.ok_or_else(payload_error)?;
            let record = decode_hook_row(&tx, raw)?;
            tx.commit()?;
            return Ok(ExtensionHookRegisterOutcome {
                record,
                unchanged: false,
            });
        }
        tx.execute(
            "INSERT INTO extension_hooks
                (project_id, install_seq, install_scope, extension_id, version, hook_id,
                 definition_json, definition_digest, priority, mode, events_json,
                 registered_by, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                project_id,
                install.install_seq,
                install.record.install_scope.as_str(),
                install.record.extension_id,
                install.record.version,
                definition.hook_id,
                canonical,
                digest,
                i64::from(definition.priority),
                definition.mode.as_str(),
                events_json,
                request.actor,
                now,
                now
            ],
        )?;
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope: install.record.install_scope,
                extension_id: &install.record.extension_id,
                version: &install.record.version,
                decision: "hook_register",
                reason: "registered",
                scope_kind: "",
                scope_id: "",
                actor: request.actor,
                now,
            },
        )?;
        let raw = load_hook_row(&tx, project_id, &definition.hook_id)?.ok_or_else(payload_error)?;
        let record = decode_hook_row(&tx, raw)?;
        tx.commit()?;
        Ok(ExtensionHookRegisterOutcome {
            record,
            unchanged: false,
        })
    }

    pub fn get_extension_hook(
        &self,
        project_id: &str,
        hook_id: &str,
    ) -> Result<ExtensionHookRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        if !is_name_token(hook_id) {
            return Err(ext_error("extension_identity"));
        }
        let raw = load_hook_row(&self.conn, project_id, hook_id)?
            .ok_or_else(|| ext_error("extension_not_found"))?;
        decode_hook_row(&self.conn, raw)
    }

    pub fn list_extension_hooks(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionHookRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        limit_ok(limit)?;
        let mut stmt = self.conn.prepare(&format!(
            "{HOOK_SELECT} WHERE project_id = ?1 ORDER BY hook_seq ASC LIMIT ?2"
        ))?;
        let raws = stmt
            .query_map(params![project_id, i64::from(limit)], raw_hook)?
            .collect::<Result<Vec<_>, _>>()?;
        raws.into_iter()
            .map(|raw| decode_hook_row(&self.conn, raw))
            .collect()
    }

    pub fn dispatch_extension_hook_event(
        &mut self,
        request: &ExtensionHookDispatchRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionHookDispatchOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_hook_dispatch(request, redactor)?;
        if request.origin == "hook" {
            return Err(ext_error("extension_hook_recursion"));
        }
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let outcome = evaluate_event(&tx, request, Some(now))?;
        tx.commit()?;
        Ok(outcome)
    }

    pub fn dry_run_extension_hook_event(
        &self,
        request: &ExtensionHookDispatchRequest<'_>,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionHookDispatchOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_hook_dispatch(request, redactor)?;
        if request.origin == "hook" {
            return Err(ext_error("extension_hook_recursion"));
        }
        evaluate_event(&self.conn, request, None)
    }

    pub fn list_extension_hook_invocations(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionHookInvocationRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        limit_ok(limit)?;
        let mut stmt = self.conn.prepare(
            "SELECT invocation_seq, hook_seq, project_id, hook_id, event_kind, event_ref,
                    idempotency_key, origin, outcome, reason, action, duration_ms, actor,
                    created_at
             FROM extension_hook_invocations
             WHERE project_id = ?1 ORDER BY invocation_seq ASC LIMIT ?2",
        )?;
        let mut rows = stmt.query(params![project_id, i64::from(limit)])?;
        let mut records = Vec::new();
        while let Some(row) = rows.next()? {
            let record = ExtensionHookInvocationRecord {
                invocation_seq: row.get(0)?,
                hook_seq: row.get(1)?,
                project_id: row.get(2)?,
                hook_id: row.get(3)?,
                event_kind: row.get(4)?,
                event_ref: row.get(5)?,
                idempotency_key: row.get(6)?,
                origin: row.get(7)?,
                outcome: row.get(8)?,
                reason: row.get(9)?,
                action: row.get(10)?,
                duration_ms: u32::try_from(row.get::<_, i64>(11)?).map_err(|_| payload_error())?,
                actor: row.get(12)?,
                created_at: row.get(13)?,
            };
            validate_invocation_record(&record)?;
            records.push(record);
        }
        Ok(records)
    }

    // -----------------------------------------------------------------------
    // Agent templates
    // -----------------------------------------------------------------------

    /// Registers a project-scoped agent template bound to an active, reviewed
    /// `agent_template` install. Free text is stored redacted; identity fields
    /// fail closed on any redactor change.
    pub fn register_extension_agent_template(
        &mut self,
        request: &ExtensionAgentTemplateRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionAgentTemplateOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_actor(request.actor)?;
        validate_key(&request.key)?;
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "actor": request.actor,
                "extension_id": request.key.extension_id,
                "version": request.key.version,
                "install_scope": request.key.scope.as_str(),
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let project_id = request.project_id;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let install = require_install(&tx, project_id, &request.key)?;
        let refusal = |tx: Transaction<'_>, label: &'static str| {
            refuse::<ExtensionAgentTemplateOutcome>(
                tx,
                project_id,
                &install.record,
                None,
                request.actor,
                now,
                label,
            )
        };
        if install.record.state == InstallState::Disabled {
            return refusal(tx, "extension_install_disabled");
        }
        let manifest = &install.record.manifest;
        if synapbench_extensions::template_entry_point(manifest).is_none() {
            return refusal(tx, "extension_executable_unsupported");
        }
        match load_review(&tx, project_id, &install)? {
            Some(review) if review.permission_digest == install.record.permission_digest => {}
            _ => return refusal(tx, "extension_permission_unreviewed"),
        }
        let context = ScopeContext::project(project_id);
        if !install_active_for(&tx, project_id, install.install_seq, &context)? {
            return refusal(tx, "extension_not_active");
        }
        let (definition, canonical) =
            match canonical_template_definition(request.definition_json, manifest, redactor) {
                Ok(pair) => pair,
                Err(error) => return refusal(tx, error.0),
            };
        let digest = content_sha256(canonical.as_bytes());
        let existing = load_template_row(&tx, project_id, &definition.template_id)?;
        if let Some(raw) = existing {
            let record = decode_template_row(&tx, raw)?;
            let stored_json = template_definition_text(&tx, record.template_seq)?;
            if record.install_seq == install.install_seq && stored_json == canonical {
                tx.commit()?;
                return Ok(ExtensionAgentTemplateOutcome {
                    record,
                    unchanged: true,
                });
            }
            tx.execute(
                "UPDATE extension_agent_templates
                 SET install_seq = ?1, install_scope = ?2, extension_id = ?3, version = ?4,
                     definition_json = ?5, definition_digest = ?6, registered_by = ?7,
                     updated_at = ?8
                 WHERE template_seq = ?9",
                params![
                    install.install_seq,
                    install.record.install_scope.as_str(),
                    install.record.extension_id,
                    install.record.version,
                    canonical,
                    digest,
                    request.actor,
                    now,
                    record.template_seq
                ],
            )?;
            insert_audit(
                &tx,
                &AuditEntry {
                    project_id,
                    install_scope: install.record.install_scope,
                    extension_id: &install.record.extension_id,
                    version: &install.record.version,
                    decision: "template_define",
                    reason: "updated",
                    scope_kind: "",
                    scope_id: "",
                    actor: request.actor,
                    now,
                },
            )?;
            let raw = load_template_row(&tx, project_id, &definition.template_id)?
                .ok_or_else(payload_error)?;
            let record = decode_template_row(&tx, raw)?;
            tx.commit()?;
            return Ok(ExtensionAgentTemplateOutcome {
                record,
                unchanged: false,
            });
        }
        tx.execute(
            "INSERT INTO extension_agent_templates
                (project_id, install_seq, install_scope, extension_id, version, template_id,
                 definition_json, definition_digest, registered_by, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                project_id,
                install.install_seq,
                install.record.install_scope.as_str(),
                install.record.extension_id,
                install.record.version,
                definition.template_id,
                canonical,
                digest,
                request.actor,
                now,
                now
            ],
        )?;
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope: install.record.install_scope,
                extension_id: &install.record.extension_id,
                version: &install.record.version,
                decision: "template_define",
                reason: "registered",
                scope_kind: "",
                scope_id: "",
                actor: request.actor,
                now,
            },
        )?;
        let raw = load_template_row(&tx, project_id, &definition.template_id)?
            .ok_or_else(payload_error)?;
        let record = decode_template_row(&tx, raw)?;
        tx.commit()?;
        Ok(ExtensionAgentTemplateOutcome {
            record,
            unchanged: false,
        })
    }

    pub fn get_extension_agent_template(
        &self,
        project_id: &str,
        template_id: &str,
    ) -> Result<ExtensionAgentTemplateRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        if !is_name_token(template_id) {
            return Err(ext_error("extension_identity"));
        }
        let raw = load_template_row(&self.conn, project_id, template_id)?
            .ok_or_else(|| ext_error("extension_not_found"))?;
        decode_template_row(&self.conn, raw)
    }

    pub fn list_extension_agent_templates(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionAgentTemplateRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        limit_ok(limit)?;
        let mut stmt = self.conn.prepare(&format!(
            "{TEMPLATE_SELECT} WHERE project_id = ?1 ORDER BY template_seq ASC LIMIT ?2"
        ))?;
        let raws = stmt
            .query_map(params![project_id, i64::from(limit)], raw_template)?
            .collect::<Result<Vec<_>, _>>()?;
        raws.into_iter()
            .map(|raw| decode_template_row(&self.conn, raw))
            .collect()
    }

    /// Returns a deterministic redacted descriptor for an active, reviewed
    /// template. Lists only currently active in-project skills; writes nothing
    /// and creates no task, attempt, worker or delegation row.
    pub fn instantiate_extension_agent_template(
        &self,
        project_id: &str,
        template_id: &str,
        actor: &str,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Value, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        validate_actor(actor)?;
        if !is_name_token(template_id) {
            return Err(ext_error("extension_identity"));
        }
        redact_unchanged(
            redactor,
            &json!({
                "project_id": project_id,
                "actor": actor,
                "template_id": template_id,
            }),
            "extension_redaction",
        )?;
        let raw = load_template_row(&self.conn, project_id, template_id)?
            .ok_or_else(|| ext_error("extension_not_found"))?;
        let record = decode_template_row(&self.conn, raw)?;
        let install = load_install_by_seq(&self.conn, project_id, record.install_seq)?
            .ok_or_else(payload_error)?;
        let context = ScopeContext::project(project_id);
        let active = install_active_for(&self.conn, project_id, record.install_seq, &context)?
            && install.record.state != InstallState::Disabled;
        let reviewed = matches!(
            load_review(&self.conn, project_id, &install)?,
            Some(review) if review.permission_digest == install.record.permission_digest
        );
        if !active || !reviewed {
            return Err(ext_error("extension_not_active"));
        }
        let active_skills = active_skill_ids(&self.conn, project_id)?;
        let descriptor = instantiate_descriptor(&record.definition, &active_skills);
        let redacted = redactor
            .redact(&descriptor)
            .map_err(|_| ext_error("extension_redaction"))?;
        if !descriptor_redaction_preserved(&descriptor, &redacted) {
            return Err(ext_error("extension_redaction"));
        }
        Ok(redacted)
    }
}

fn descriptor_redaction_preserved(original: &Value, redacted: &Value) -> bool {
    let (Some(original_map), Some(redacted_map)) = (original.as_object(), redacted.as_object())
    else {
        return false;
    };
    if original_map.len() != redacted_map.len() {
        return false;
    }
    fn same_shape(left: &Value, right: &Value) -> bool {
        match (left, right) {
            (Value::Array(left), Value::Array(right)) => left.len() == right.len(),
            (Value::Object(left), Value::Object(right)) => {
                left.len() == right.len() && left.keys().all(|key| right.contains_key(key))
            }
            (Value::String(_), Value::String(_)) => true,
            (Value::Bool(_), Value::Bool(_)) => true,
            (Value::Number(_), Value::Number(_)) => true,
            (Value::Null, Value::Null) => true,
            _ => false,
        }
    }
    for (key, value) in original_map {
        let Some(candidate) = redacted_map.get(key) else {
            return false;
        };
        // Free-text fields may be redacted but must keep their JSON shape;
        // identity, token and reference fields must stay byte-identical.
        if matches!(key.as_str(), "instructions" | "objectives" | "acceptance") {
            if !same_shape(value, candidate) {
                return false;
            }
        } else if value != candidate {
            return false;
        }
    }
    true
}

fn hook_definition_text(conn: &Connection, hook_seq: i64) -> Result<String, StorageError> {
    conn.query_row(
        "SELECT definition_json FROM extension_hooks WHERE hook_seq = ?1",
        params![hook_seq],
        |row| row.get(0),
    )
    .map_err(Into::into)
}

fn validate_hook_dispatch(
    request: &ExtensionHookDispatchRequest<'_>,
    redactor: &dyn PayloadRedactor,
) -> Result<(), StorageError> {
    validate_project(request.project_id)?;
    validate_actor(request.actor)?;
    if HookEventKind::from_label(request.event_kind).is_none() {
        return Err(ext_error("extension_hook_event"));
    }
    if !is_host_token(request.event_ref, MAX_HOOK_EVENT_REF_CHARS)
        || !is_host_token(request.idempotency_key, MAX_HOOK_EVENT_REF_CHARS)
    {
        return Err(ext_error("extension_hook_request"));
    }
    if !matches!(request.origin, "host" | "hook") {
        return Err(ext_error("extension_hook_origin"));
    }
    if let Some(tool_name) = request.tool_name
        && !is_name_token(tool_name)
    {
        return Err(ext_error("extension_hook_request"));
    }
    if let Some(task_id) = request.task_id
        && !is_host_token(task_id, 64)
    {
        return Err(ext_error("extension_hook_request"));
    }
    redact_unchanged(
        redactor,
        &json!({
            "project_id": request.project_id,
            "actor": request.actor,
            "event_kind": request.event_kind,
            "event_ref": request.event_ref,
            "origin": request.origin,
            "idempotency_key": request.idempotency_key,
            "tool_name": request.tool_name,
            "task_id": request.task_id,
        }),
        "extension_redaction",
    )?;
    Ok(())
}

fn validate_invocation_record(record: &ExtensionHookInvocationRecord) -> Result<(), StorageError> {
    if !is_name_token(&record.hook_id)
        || HookEventKind::from_label(&record.event_kind).is_none()
        || HookOutcome::from_label(&record.outcome).is_none()
        || !is_name_token(&record.reason)
        || !matches!(record.action.as_str(), "" | "deny" | "require_approval")
        || record.duration_ms > synapbench_extensions::MAX_HOOK_DURATION_MS
        || !is_host_token(&record.event_ref, MAX_HOOK_EVENT_REF_CHARS)
        || !is_host_token(&record.idempotency_key, MAX_HOOK_EVENT_REF_CHARS)
        || !matches!(record.origin.as_str(), "host" | "hook")
        || !is_name_token(&record.actor)
    {
        return Err(payload_error());
    }
    Ok(())
}

/// Evaluates all matching registered hooks in deterministic order. When `now`
/// is `Some`, invocation rows and audit rows are written; `None` is a pure
/// read-only dry run that consumes no budget and writes nothing.
fn evaluate_event(
    conn: &Connection,
    request: &ExtensionHookDispatchRequest<'_>,
    now: Option<i64>,
) -> Result<ExtensionHookDispatchOutcome, StorageError> {
    let event = HookEventKind::from_label(request.event_kind)
        .ok_or_else(|| ext_error("extension_hook_event"))?;
    let raws = all_hook_rows(conn, request.project_id)?;
    let context = ScopeContext::project(request.project_id);
    let mut records: Vec<(ExtensionHookRecord, InstallRow)> = Vec::new();
    for raw in raws {
        let record = decode_hook_row(conn, raw)?;
        let install = load_install_by_seq(conn, request.project_id, record.install_seq)?
            .ok_or_else(payload_error)?;
        let rules = install_rules(conn, request.project_id, record.install_seq)?;
        let availability = resolve_availability(&rules, &context);
        if install.record.state == InstallState::Disabled || availability != Availability::Active {
            continue;
        }
        records.push((record, install));
    }
    records.sort_by(|left, right| {
        right
            .0
            .definition
            .priority
            .cmp(&left.0.definition.priority)
            .then_with(|| left.0.hook_seq.cmp(&right.0.hook_seq))
    });
    let mut evaluations = Vec::new();
    let mut conclusions = Vec::new();
    for (record, install) in &records {
        if !matches_hook_event(
            &record.definition,
            event,
            request.tool_name,
            request.task_id,
        ) {
            continue;
        }
        let prior: i64 = conn.query_row(
            "SELECT COUNT(*) FROM extension_hook_invocations
             WHERE hook_seq = ?1
               AND outcome NOT IN ('skipped_budget', 'duplicate', 'skipped_recursion')",
            params![record.hook_seq],
            |row| row.get(0),
        )?;
        let duplicate: bool = if record.definition.idempotent {
            conn.query_row(
                "SELECT EXISTS (
                    SELECT 1 FROM extension_hook_invocations
                    WHERE hook_seq = ?1 AND idempotency_key = ?2
                      AND outcome NOT IN ('skipped_budget', 'duplicate', 'skipped_recursion'))",
                params![record.hook_seq, request.idempotency_key],
                |row| row.get(0),
            )?
        } else {
            false
        };
        let prior = u32::try_from(prior).unwrap_or(u32::MAX);
        let evaluation = evaluate_hook(&record.definition, prior, duplicate);
        let mut invocation_seq: Option<i64> = None;
        let recorded = evaluation.record && now.is_some();
        let action = evaluation.action.map(HookActionKind::as_str).unwrap_or("");
        let duration = record.definition.fixture_duration_ms;
        if recorded {
            conn.execute(
                "INSERT INTO extension_hook_invocations
                    (hook_seq, project_id, hook_id, event_kind, event_ref, idempotency_key,
                     origin, outcome, reason, action, duration_ms, actor, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    record.hook_seq,
                    request.project_id,
                    record.hook_id,
                    request.event_kind,
                    request.event_ref,
                    request.idempotency_key,
                    request.origin,
                    evaluation.outcome.as_str(),
                    evaluation.reason,
                    action,
                    i64::from(duration),
                    request.actor,
                    now.unwrap_or_default(),
                ],
            )?;
            invocation_seq = Some(conn.last_insert_rowid());
        }
        if let Some(now) = now {
            insert_audit(
                conn,
                &AuditEntry {
                    project_id: request.project_id,
                    install_scope: install.record.install_scope,
                    extension_id: &install.record.extension_id,
                    version: &install.record.version,
                    decision: "hook",
                    reason: &evaluation.reason,
                    scope_kind: "project",
                    scope_id: request.project_id,
                    actor: request.actor,
                    now,
                },
            )?;
        }
        evaluations.push(ExtensionHookEvaluationRecord {
            hook_seq: record.hook_seq,
            hook_id: record.hook_id.clone(),
            outcome: evaluation.outcome.as_str().to_string(),
            reason: evaluation.reason.clone(),
            action: action.to_string(),
            duration_ms: duration,
            recorded,
            invocation_seq,
        });
        conclusions.push(evaluation);
    }
    let decision = aggregate_hook_decision(&conclusions);
    Ok(ExtensionHookDispatchOutcome {
        decision: decision.decision.to_string(),
        reason: decision.reason,
        evaluations,
    })
}

// ---------------------------------------------------------------------------
// Agent template row decoding
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionAgentTemplateRequest<'a> {
    pub project_id: &'a str,
    pub key: ExtensionKey<'a>,
    pub actor: &'a str,
    /// Raw strict agent template definition JSON text.
    pub definition_json: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionAgentTemplateRecord {
    pub template_seq: i64,
    pub project_id: String,
    pub install_seq: i64,
    pub extension_id: String,
    pub version: String,
    pub template_id: String,
    pub definition: AgentTemplateDefinition,
    pub registered_by: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionAgentTemplateOutcome {
    pub record: ExtensionAgentTemplateRecord,
    pub unchanged: bool,
}

struct RawTemplateRow {
    template_seq: i64,
    project_id: String,
    install_seq: i64,
    extension_id: String,
    version: String,
    template_id: String,
    definition_json: String,
    definition_digest: String,
    registered_by: String,
    created_at: i64,
    updated_at: i64,
}

const TEMPLATE_SELECT: &str = "SELECT template_seq, project_id, install_seq, extension_id, version, \
    template_id, definition_json, definition_digest, registered_by, created_at, updated_at \
    FROM extension_agent_templates";

fn raw_template(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawTemplateRow> {
    Ok(RawTemplateRow {
        template_seq: row.get(0)?,
        project_id: row.get(1)?,
        install_seq: row.get(2)?,
        extension_id: row.get(3)?,
        version: row.get(4)?,
        template_id: row.get(5)?,
        definition_json: row.get(6)?,
        definition_digest: row.get(7)?,
        registered_by: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

fn load_template_row(
    conn: &Connection,
    project_id: &str,
    template_id: &str,
) -> Result<Option<RawTemplateRow>, StorageError> {
    Ok(conn
        .query_row(
            &format!("{TEMPLATE_SELECT} WHERE project_id = ?1 AND template_id = ?2"),
            params![project_id, template_id],
            raw_template,
        )
        .optional()?)
}

struct DecodedTemplateRow {
    record: ExtensionAgentTemplateRecord,
}

fn decode_template_row_inner(
    conn: &Connection,
    raw: RawTemplateRow,
) -> Result<DecodedTemplateRow, StorageError> {
    let install =
        load_install_by_seq(conn, &raw.project_id, raw.install_seq)?.ok_or_else(payload_error)?;
    if install.record.extension_id != raw.extension_id || install.record.version != raw.version {
        return Err(payload_error());
    }
    let definition = parse_agent_template(&raw.definition_json, &install.record.manifest)
        .map_err(|_| payload_error())?;
    if definition.template_id != raw.template_id
        || content_sha256(raw.definition_json.as_bytes()) != raw.definition_digest
        || !is_name_token(&raw.registered_by)
    {
        return Err(payload_error());
    }
    Ok(DecodedTemplateRow {
        record: ExtensionAgentTemplateRecord {
            template_seq: raw.template_seq,
            project_id: raw.project_id,
            install_seq: raw.install_seq,
            extension_id: raw.extension_id,
            version: raw.version,
            template_id: raw.template_id,
            definition,
            registered_by: raw.registered_by,
            created_at: raw.created_at,
            updated_at: raw.updated_at,
        },
    })
}

fn decode_template_row(
    conn: &Connection,
    raw: RawTemplateRow,
) -> Result<ExtensionAgentTemplateRecord, StorageError> {
    Ok(decode_template_row_inner(conn, raw)?.record)
}

fn template_definition_text(conn: &Connection, template_seq: i64) -> Result<String, StorageError> {
    conn.query_row(
        "SELECT definition_json FROM extension_agent_templates WHERE template_seq = ?1",
        params![template_seq],
        |row| row.get(0),
    )
    .map_err(Into::into)
}

fn active_skill_ids(conn: &Connection, project_id: &str) -> Result<Vec<String>, StorageError> {
    let installs = crate::extensions::visible_installs(conn, project_id)?;
    let context = ScopeContext::project(project_id);
    let mut ids = Vec::new();
    for install in installs {
        if install.record.extension_type != synapbench_extensions::ExtensionType::Skill
            || install.record.state == InstallState::Disabled
        {
            continue;
        }
        let rules = install_rules(conn, project_id, install.install_seq)?;
        if resolve_availability(&rules, &context) == Availability::Active
            && !ids.contains(&install.record.extension_id)
        {
            ids.push(install.record.extension_id.clone());
        }
    }
    ids.sort();
    Ok(ids)
}
