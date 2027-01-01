//! WP09 slice 4 (declarative workflows): strict workflow template registration,
//! parameterized runs over the existing WP05 durable task lifecycle and the
//! durable node/attempt state machine.
//!
//! Workflow runs never schedule or spawn anything themselves: starting a run
//! creates one ordinary WP05 durable task in the same transaction, node
//! dispatch requires that task's current claim and lease proof, checkpoint
//! nodes write the existing WP05 checkpoint, and finalization applies the
//! handover-contract outcome precedence over the recorded node states.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_core::task::TaskStatus;
use impkeeper_extensions::{
    ExpandedPlan, InstallState, MAX_WORKFLOW_NODES, ScopeContext, WorkflowCondition,
    WorkflowDefinition, WorkflowNodeKind, canonical_json, content_sha256, evaluate_condition,
    expand_workflow_plan, is_host_token, is_name_token, is_terminal_node_state,
    node_blocks_dependency, parse_workflow_definition, resolve_workflow_parameters,
    validate_attempt_outcome, workflow_entry_point, workflow_outcome,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

use crate::db::{Database, insert_task_tx, load_task, save_checkpoint_tx};
use crate::error::StorageError;
use crate::extensions::{
    AuditEntry, ExtensionKey, MAX_EXTENSION_ACTOR_CHARS, ext_error, insert_audit,
    install_active_for, limit_ok, load_install_by_seq, load_review, payload_error, pure_error,
    redact_unchanged, refuse, require_extension_schema, require_install, validate_actor,
    validate_key, validate_project,
};

const MAX_RUN_KEY_CHARS: usize = 48;
const MAX_EXPANDED_NODE_ID_CHARS: usize = 64;
const MAX_WORKFLOW_ATTEMPTS: u32 = 4;

/// Digest domain for workflow evidence records. The `synapbench-` prefix is
/// part of the persisted digest input and must never change; pin it with a
/// literal test below.
pub const WORKFLOW_EVIDENCE_DOMAIN: &str = "synapbench-extension-workflow-evidence-v1";

// ---------------------------------------------------------------------------
// Requests and records
// ---------------------------------------------------------------------------

pub struct ExtensionWorkflowTemplateRequest<'a> {
    pub project_id: &'a str,
    pub key: ExtensionKey<'a>,
    pub actor: &'a str,
    /// Raw strict workflow template definition JSON text.
    pub definition_json: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionWorkflowTemplateRecord {
    pub workflow_seq: i64,
    pub project_id: String,
    pub install_seq: i64,
    pub extension_id: String,
    pub version: String,
    pub definition: WorkflowDefinition,
    pub registered_by: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionWorkflowTemplateOutcome {
    pub record: ExtensionWorkflowTemplateRecord,
    pub unchanged: bool,
}

pub struct ExtensionWorkflowStartRequest<'a> {
    pub project_id: &'a str,
    pub key: ExtensionKey<'a>,
    pub run_key: &'a str,
    /// Raw JSON object with typed parameter values (at most 8 KiB).
    pub parameters_json: &'a str,
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionWorkflowRunRecord {
    pub run_seq: i64,
    pub project_id: String,
    pub install_seq: i64,
    pub extension_id: String,
    pub version: String,
    pub run_key: String,
    pub task_id: String,
    pub parameters_json: String,
    pub parameters_digest: String,
    pub max_concurrency: u32,
    pub budget_units_total: u64,
    pub budget_units_used: u64,
    pub state: String,
    pub created_by: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionWorkflowNodeRecord {
    pub node_seq: i64,
    pub run_seq: i64,
    pub project_id: String,
    pub node_id: String,
    pub kind: WorkflowNodeKind,
    pub tool: Option<String>,
    pub operation: Option<String>,
    pub template: Option<String>,
    pub depends_on: Vec<String>,
    pub conditions: Vec<WorkflowCondition>,
    pub optional: bool,
    pub retries: u32,
    pub requires_approval: bool,
    pub checkpoint: bool,
    pub budget_units: u32,
    pub state: String,
    pub attempts: u32,
    pub last_reason: String,
    pub evidence_digest: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionWorkflowRunDetail {
    pub run: ExtensionWorkflowRunRecord,
    pub nodes: Vec<ExtensionWorkflowNodeRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionWorkflowStartOutcome {
    pub detail: ExtensionWorkflowRunDetail,
    pub unchanged: bool,
}

pub struct ExtensionWorkflowDispatchRequest<'a> {
    pub project_id: &'a str,
    pub actor: &'a str,
    pub run_seq: i64,
    pub node_id: &'a str,
    pub owner: &'a str,
    pub lease_epoch: u32,
    pub expected_task_version: u32,
    /// True only when the orchestrator verified an approved, unexpired WP02
    /// approval bound to this run's durable task.
    pub approval_cleared: bool,
    /// Checkpoint steps this node dispatch depends on; the orchestrator task
    /// dispatch gate refuses a steered step (`steering_invalidated`).
    pub steps: &'a [i64],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionWorkflowDispatchOutcome {
    /// `dispatched`, `already_dispatched`, `approval_required`,
    /// `waiting_approval`, `concurrency_limited`, `not_ready`,
    /// `skipped_dependency_failed`, `skipped_condition` or `skipped_budget`.
    pub outcome: String,
    pub reason: String,
    pub node: ExtensionWorkflowNodeRecord,
    pub attempt: Option<u32>,
}

/// Read-only result of one workflow node dispatch preflight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtensionWorkflowDispatchPreflight {
    /// The node can dispatch now; `attempt` is the attempt number the dispatch
    /// would record (used to derive a fresh admitted action id per attempt).
    Dispatchable { attempt: u32 },
    /// The node would not dispatch (already dispatched, waiting on approval,
    /// dependency, condition, run budget or concurrency); the dispatch call
    /// returns that outcome without an impact admission.
    Blocked,
}

pub struct ExtensionWorkflowNodeFinishRequest<'a> {
    pub project_id: &'a str,
    pub actor: &'a str,
    pub run_seq: i64,
    pub node_id: &'a str,
    pub owner: &'a str,
    pub lease_epoch: u32,
    pub expected_task_version: u32,
    pub attempt: u32,
    pub outcome: &'a str,
    pub reason: &'a str,
    pub evidence_digest: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionWorkflowNodeFinishOutcome {
    pub node: ExtensionWorkflowNodeRecord,
    pub checkpoint_written: bool,
}

pub struct ExtensionWorkflowWaitRequest<'a> {
    pub project_id: &'a str,
    pub actor: &'a str,
    pub run_seq: i64,
    pub node_id: &'a str,
    pub reason: &'a str,
}

pub struct ExtensionWorkflowFinalizeRequest<'a> {
    pub project_id: &'a str,
    pub actor: &'a str,
    pub run_seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionWorkflowNodeAttemptRecord {
    pub attempt_seq: i64,
    pub node_seq: i64,
    pub run_seq: i64,
    pub project_id: String,
    pub node_id: String,
    pub attempt: u32,
    pub outcome: String,
    pub reason: String,
    pub evidence_digest: String,
    pub actor: String,
    pub created_at: i64,
}

// ---------------------------------------------------------------------------
// Workflow template storage
// ---------------------------------------------------------------------------

struct RawWorkflowTemplateRow {
    workflow_seq: i64,
    project_id: String,
    install_seq: i64,
    extension_id: String,
    version: String,
    definition_json: String,
    definition_digest: String,
    registered_by: String,
    created_at: i64,
    updated_at: i64,
}

const WORKFLOW_TEMPLATE_SELECT: &str = "SELECT workflow_seq, project_id, install_seq, extension_id, \
    version, definition_json, definition_digest, registered_by, created_at, updated_at \
    FROM extension_workflow_templates";

fn raw_workflow_template(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawWorkflowTemplateRow> {
    Ok(RawWorkflowTemplateRow {
        workflow_seq: row.get(0)?,
        project_id: row.get(1)?,
        install_seq: row.get(2)?,
        extension_id: row.get(3)?,
        version: row.get(4)?,
        definition_json: row.get(5)?,
        definition_digest: row.get(6)?,
        registered_by: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

fn load_workflow_template_row(
    conn: &Connection,
    project_id: &str,
    extension_id: &str,
) -> Result<Option<RawWorkflowTemplateRow>, StorageError> {
    Ok(conn
        .query_row(
            &format!("{WORKFLOW_TEMPLATE_SELECT} WHERE project_id = ?1 AND extension_id = ?2"),
            params![project_id, extension_id],
            raw_workflow_template,
        )
        .optional()?)
}

fn decode_workflow_template_row(
    conn: &Connection,
    raw: RawWorkflowTemplateRow,
) -> Result<ExtensionWorkflowTemplateRecord, StorageError> {
    let install =
        load_install_by_seq(conn, &raw.project_id, raw.install_seq)?.ok_or_else(payload_error)?;
    if install.record.extension_id != raw.extension_id || install.record.version != raw.version {
        return Err(payload_error());
    }
    let definition =
        parse_workflow_definition(&raw.definition_json).map_err(|_| payload_error())?;
    if content_sha256(raw.definition_json.as_bytes()) != raw.definition_digest
        || !is_name_token(&raw.registered_by)
    {
        return Err(payload_error());
    }
    Ok(ExtensionWorkflowTemplateRecord {
        workflow_seq: raw.workflow_seq,
        project_id: raw.project_id,
        install_seq: raw.install_seq,
        extension_id: raw.extension_id,
        version: raw.version,
        definition,
        registered_by: raw.registered_by,
        created_at: raw.created_at,
        updated_at: raw.updated_at,
    })
}

fn workflow_template_text(conn: &Connection, workflow_seq: i64) -> Result<String, StorageError> {
    conn.query_row(
        "SELECT definition_json FROM extension_workflow_templates WHERE workflow_seq = ?1",
        params![workflow_seq],
        |row| row.get(0),
    )
    .map_err(Into::into)
}

fn canonical_workflow_definition(
    definition_json: &str,
    redactor: &dyn PayloadRedactor,
) -> Result<(WorkflowDefinition, String), &'static str> {
    let definition = parse_workflow_definition(definition_json).map_err(|error| error.label())?;
    let value: Value =
        serde_json::from_str(definition_json).map_err(|_| "extension_workflow_parse")?;
    let redacted = redactor.redact(&value).map_err(|_| "extension_redaction")?;
    if redacted != value {
        return Err("extension_redaction");
    }
    let canonical = canonical_json(&value);
    let reparsed = parse_workflow_definition(&canonical).map_err(|_| "extension_workflow_parse")?;
    if reparsed != definition {
        return Err("extension_workflow_parse");
    }
    Ok((definition, canonical))
}

/// Registered workflow templates whose installs are currently active and
/// reviewed in the calling project, keyed by extension id. Used for bounded
/// subworkflow expansion.
fn active_workflow_templates(
    conn: &Connection,
    project_id: &str,
) -> Result<BTreeMap<String, WorkflowDefinition>, StorageError> {
    let mut stmt = conn.prepare(&format!(
        "{WORKFLOW_TEMPLATE_SELECT} WHERE project_id = ?1 ORDER BY workflow_seq ASC"
    ))?;
    let raws = stmt
        .query_map(params![project_id], raw_workflow_template)?
        .collect::<Result<Vec<_>, _>>()?;
    let context = ScopeContext::project(project_id);
    let mut map = BTreeMap::new();
    for raw in raws {
        let record = decode_workflow_template_row(conn, raw)?;
        let install =
            load_install_by_seq(conn, project_id, record.install_seq)?.ok_or_else(payload_error)?;
        if install.record.state == InstallState::Disabled {
            continue;
        }
        let active = install_active_for(conn, project_id, record.install_seq, &context)?;
        let reviewed = matches!(
            load_review(conn, project_id, &install)?,
            Some(review) if review.permission_digest == install.record.permission_digest
        );
        if active && reviewed {
            map.insert(record.extension_id, record.definition);
        }
    }
    Ok(map)
}

// ---------------------------------------------------------------------------
// Workflow run and node decoding
// ---------------------------------------------------------------------------

type RawRunRow = (
    i64,
    String,
    i64,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    i64,
    i64,
    String,
    String,
    i64,
    i64,
);

const RUN_SELECT: &str = "SELECT run_seq, project_id, install_seq, install_scope, extension_id, \
    version, run_key, task_id, definition_digest, parameters_json, parameters_digest, plan_json, \
    max_concurrency, budget_units_total, budget_units_used, state, created_by, created_at, \
    updated_at FROM extension_workflow_runs";

fn raw_run(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawRunRow> {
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
        row.get(15)?,
        row.get(16)?,
        row.get(17)?,
        row.get(18)?,
    ))
}

fn decode_run_row(
    conn: &Connection,
    raw: RawRunRow,
) -> Result<ExtensionWorkflowRunRecord, StorageError> {
    let (
        run_seq,
        project_id,
        install_seq,
        _scope,
        extension_id,
        version,
        run_key,
        task_id,
        definition_digest,
        parameters_json,
        parameters_digest,
        plan_json,
        max_concurrency,
        budget_units_total,
        budget_units_used,
        state,
        created_by,
        created_at,
        updated_at,
    ) = raw;
    let install = load_install_by_seq(conn, &project_id, install_seq)?.ok_or_else(payload_error)?;
    if install.record.extension_id != extension_id || install.record.version != version {
        return Err(payload_error());
    }
    if !is_host_token(&run_key, MAX_RUN_KEY_CHARS)
        || !is_name_token(&task_id)
        || !impkeeper_extensions::is_host_token(&task_id, 64)
        || parameters_digest.len() != 64
        || !parameters_digest
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || definition_digest.len() != 64
        || !definition_digest
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || max_concurrency <= 0
        || max_concurrency > 4
        || budget_units_total <= 0
        || budget_units_used < 0
        || budget_units_used > budget_units_total
        || !impkeeper_extensions::WORKFLOW_RUN_STATES.contains(&state.as_str())
        || !is_name_token(&created_by)
    {
        return Err(payload_error());
    }
    let _ = plan_nodes_from_json(&plan_json, max_concurrency, budget_units_total)?;
    // Parameters must stay a canonical JSON object with an intact digest.
    let params: Value = serde_json::from_str(&parameters_json).map_err(|_| payload_error())?;
    if !params.is_object() || canonical_json(&params) != parameters_json {
        return Err(payload_error());
    }
    if impkeeper_extensions::workflow_parameters_digest(&parameters_json) != parameters_digest {
        return Err(payload_error());
    }
    Ok(ExtensionWorkflowRunRecord {
        run_seq,
        project_id,
        install_seq,
        extension_id,
        version,
        run_key,
        task_id,
        parameters_json,
        parameters_digest,
        max_concurrency: u32::try_from(max_concurrency).map_err(|_| payload_error())?,
        budget_units_total: u64::try_from(budget_units_total).map_err(|_| payload_error())?,
        budget_units_used: u64::try_from(budget_units_used).map_err(|_| payload_error())?,
        state,
        created_by,
        created_at,
        updated_at,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PlanNodeSnapshot {
    id: String,
    kind: String,
    tool: Option<String>,
    operation: Option<String>,
    template: Option<String>,
    depends_on: Vec<String>,
    optional: bool,
    retries: i64,
    requires_approval: bool,
    checkpoint: bool,
    budget_units: i64,
}

fn plan_nodes_from_json(
    plan_json: &str,
    max_concurrency: i64,
    budget_units_total: i64,
) -> Result<Vec<PlanNodeSnapshot>, StorageError> {
    let value: Value = serde_json::from_str(plan_json).map_err(|_| payload_error())?;
    let map = value.as_object().ok_or_else(payload_error)?;
    if map.len() != 3
        || !map.contains_key("max_concurrency")
        || !map.contains_key("budget_units")
        || !map.contains_key("nodes")
        || map.get("max_concurrency").and_then(Value::as_i64) != Some(max_concurrency)
        || map.get("budget_units").and_then(Value::as_i64) != Some(budget_units_total)
    {
        return Err(payload_error());
    }
    let nodes = map
        .get("nodes")
        .and_then(Value::as_array)
        .ok_or_else(payload_error)?;
    if nodes.is_empty() || nodes.len() > MAX_WORKFLOW_NODES {
        return Err(payload_error());
    }
    let mut snapshots = Vec::with_capacity(nodes.len());
    let mut ids = BTreeSet::new();
    for node in nodes {
        let object = node.as_object().ok_or_else(payload_error)?;
        if object.len() != 12
            || ![
                "id",
                "kind",
                "tool",
                "operation",
                "template",
                "depends_on",
                "conditions",
                "optional",
                "retries",
                "requires_approval",
                "checkpoint",
                "budget_units",
            ]
            .iter()
            .all(|key| object.contains_key(*key))
        {
            return Err(payload_error());
        }
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(payload_error)?;
        if !is_expanded_node_id(id) || !ids.insert(id.to_string()) {
            return Err(payload_error());
        }
        let kind = object
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(payload_error)?;
        let optional_text = |key: &str| -> Result<Option<String>, StorageError> {
            match object.get(key).ok_or_else(payload_error)? {
                Value::Null => Ok(None),
                Value::String(value)
                    if is_name_token(value) || impkeeper_extensions::is_extension_id(value) =>
                {
                    Ok(Some(value.clone()))
                }
                _ => Err(payload_error()),
            }
        };
        let tool = optional_text("tool")?;
        let operation = optional_text("operation")?;
        let template = optional_text("template")?;
        match kind {
            "tool" => {
                if tool.is_none() || operation.is_none() || template.is_some() {
                    return Err(payload_error());
                }
            }
            "agent" => {
                if tool.is_some()
                    || operation.is_some()
                    || template
                        .as_deref()
                        .is_none_or(|value| !impkeeper_extensions::is_extension_id(value))
                {
                    return Err(payload_error());
                }
            }
            _ => return Err(payload_error()),
        }
        let depends_on = match object.get("depends_on").ok_or_else(payload_error)? {
            Value::Array(items) => {
                let mut deps = Vec::with_capacity(items.len());
                let mut seen = BTreeSet::new();
                for item in items {
                    let id = item.as_str().ok_or_else(payload_error)?;
                    if !is_expanded_node_id(id) || !seen.insert(id.to_string()) {
                        return Err(payload_error());
                    }
                    deps.push(id.to_string());
                }
                deps
            }
            _ => return Err(payload_error()),
        };
        let conditions = object
            .get("conditions")
            .and_then(Value::as_array)
            .ok_or_else(payload_error)?;
        for condition in conditions {
            let condition = condition.as_object().ok_or_else(payload_error)?;
            if condition.len() != 2
                || !condition.contains_key("parameter")
                || !condition.contains_key("equals")
            {
                return Err(payload_error());
            }
            let parameter = condition
                .get("parameter")
                .and_then(Value::as_str)
                .ok_or_else(payload_error)?;
            let equals = condition.get("equals").ok_or_else(payload_error)?;
            if !is_name_token(parameter)
                || !matches!(equals, Value::String(_) | Value::Number(_) | Value::Bool(_))
            {
                return Err(payload_error());
            }
        }
        let optional = object
            .get("optional")
            .and_then(Value::as_bool)
            .ok_or_else(payload_error)?;
        let requires_approval = object
            .get("requires_approval")
            .and_then(Value::as_bool)
            .ok_or_else(payload_error)?;
        let checkpoint = object
            .get("checkpoint")
            .and_then(Value::as_bool)
            .ok_or_else(payload_error)?;
        let retries = object
            .get("retries")
            .and_then(Value::as_i64)
            .ok_or_else(payload_error)?;
        let budget_units = object
            .get("budget_units")
            .and_then(Value::as_i64)
            .ok_or_else(payload_error)?;
        if !(0..=3).contains(&retries) || !(1..=1000).contains(&budget_units) {
            return Err(payload_error());
        }
        snapshots.push(PlanNodeSnapshot {
            id: id.to_string(),
            kind: kind.to_string(),
            tool,
            operation,
            template,
            depends_on,
            optional,
            retries,
            requires_approval,
            checkpoint,
            budget_units,
        });
    }
    for snapshot in &snapshots {
        for dep in &snapshot.depends_on {
            if dep == &snapshot.id || !ids.contains(dep) {
                return Err(payload_error());
            }
        }
    }
    Ok(snapshots)
}

fn plan_to_value(plan: &ExpandedPlan) -> Value {
    let nodes: Vec<Value> = plan
        .nodes
        .iter()
        .map(|node| {
            json!({
                "id": node.id,
                "kind": node.kind.as_str(),
                "tool": node.tool,
                "operation": node.operation,
                "template": node.template,
                "depends_on": node.depends_on,
                "conditions": node
                    .conditions
                    .iter()
                    .map(|condition| json!({
                        "parameter": condition.parameter,
                        "equals": condition.equals,
                    }))
                    .collect::<Vec<_>>(),
                "optional": node.optional,
                "retries": node.retries,
                "requires_approval": node.requires_approval,
                "checkpoint": node.checkpoint,
                "budget_units": node.budget_units,
            })
        })
        .collect();
    json!({
        "max_concurrency": plan.max_concurrency,
        "budget_units": plan.budget_units,
        "nodes": nodes,
    })
}

type RawNodeRow = (
    i64,
    i64,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    i64,
    i64,
    i64,
    i64,
    String,
    i64,
    String,
    String,
    i64,
);

const NODE_SELECT: &str = "SELECT node_seq, run_seq, project_id, node_id, kind, tool, operation, \
    template, depends_on_json, conditions_json, optional, retries, requires_approval, checkpoint, \
    budget_units, state, attempts, last_reason, evidence_digest, updated_at \
    FROM extension_workflow_nodes";

fn raw_node(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawNodeRow> {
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
        row.get(15)?,
        row.get(16)?,
        row.get(17)?,
        row.get(18)?,
        row.get(19)?,
    ))
}

fn is_expanded_node_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_EXPANDED_NODE_ID_CHARS
        && !value.starts_with('/')
        && !value.ends_with('/')
        && !value.contains("//")
        && value.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'/')
        })
        && value.split('/').all(|segment| {
            let bytes = segment.as_bytes();
            !bytes.is_empty()
                && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
                && bytes.iter().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')
                })
        })
}

fn decode_node_row(raw: RawNodeRow) -> Result<ExtensionWorkflowNodeRecord, StorageError> {
    let (
        node_seq,
        run_seq,
        project_id,
        node_id,
        kind_label,
        tool,
        operation,
        template,
        depends_on_json,
        conditions_json,
        optional,
        retries,
        requires_approval,
        checkpoint,
        budget_units,
        state,
        attempts,
        last_reason,
        evidence_digest,
        updated_at,
    ) = raw;
    let kind = WorkflowNodeKind::from_label(&kind_label).ok_or_else(payload_error)?;
    if !matches!(kind, WorkflowNodeKind::Tool | WorkflowNodeKind::Agent)
        || !is_expanded_node_id(&node_id)
        || !is_terminal_node_state(&state)
            && !impkeeper_extensions::WORKFLOW_NODE_STATES.contains(&state.as_str())
        || !(0..=3).contains(&retries)
        || budget_units <= 0
        || budget_units > 1000
        || attempts < 0
        || attempts > i64::from(MAX_WORKFLOW_ATTEMPTS)
        || !matches!(optional, 0 | 1)
        || !matches!(requires_approval, 0 | 1)
        || !matches!(checkpoint, 0 | 1)
        || !(last_reason.is_empty() || is_name_token(&last_reason))
        || !(evidence_digest.is_empty()
            || (evidence_digest.len() == 64
                && evidence_digest
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())))
    {
        return Err(payload_error());
    }
    match kind {
        WorkflowNodeKind::Tool => {
            if !is_name_token(&tool)
                || !is_name_token(&operation)
                || !template.is_empty()
                || !is_name_token(&tool)
            {
                return Err(payload_error());
            }
        }
        WorkflowNodeKind::Agent => {
            if !impkeeper_extensions::is_extension_id(&template)
                || !tool.is_empty()
                || !operation.is_empty()
            {
                return Err(payload_error());
            }
        }
        WorkflowNodeKind::Subworkflow => return Err(payload_error()),
    }
    let depends_on = parse_expanded_id_list(&depends_on_json)?;
    let conditions = parse_conditions_json(&conditions_json)?;
    Ok(ExtensionWorkflowNodeRecord {
        node_seq,
        run_seq,
        project_id,
        node_id,
        kind,
        tool: (!tool.is_empty()).then_some(tool),
        operation: (!operation.is_empty()).then_some(operation),
        template: (!template.is_empty()).then_some(template),
        depends_on,
        conditions,
        optional: optional == 1,
        retries: u32::try_from(retries).map_err(|_| payload_error())?,
        requires_approval: requires_approval == 1,
        checkpoint: checkpoint == 1,
        budget_units: u32::try_from(budget_units).map_err(|_| payload_error())?,
        state,
        attempts: u32::try_from(attempts).map_err(|_| payload_error())?,
        last_reason,
        evidence_digest,
        updated_at,
    })
}

fn parse_expanded_id_list(text: &str) -> Result<Vec<String>, StorageError> {
    let value: Value = serde_json::from_str(text).map_err(|_| payload_error())?;
    let items = value.as_array().ok_or_else(payload_error)?;
    let mut ids = Vec::with_capacity(items.len());
    let mut seen = BTreeSet::new();
    for item in items {
        let id = item.as_str().ok_or_else(payload_error)?;
        if !is_expanded_node_id(id) || !seen.insert(id.to_string()) {
            return Err(payload_error());
        }
        ids.push(id.to_string());
    }
    Ok(ids)
}

fn parse_conditions_json(text: &str) -> Result<Vec<WorkflowCondition>, StorageError> {
    let value: Value = serde_json::from_str(text).map_err(|_| payload_error())?;
    let items = value.as_array().ok_or_else(payload_error)?;
    if items.len() > 16 {
        return Err(payload_error());
    }
    let mut conditions = Vec::with_capacity(items.len());
    for item in items {
        let map = item.as_object().ok_or_else(payload_error)?;
        if map.len() != 2 || !map.contains_key("parameter") || !map.contains_key("equals") {
            return Err(payload_error());
        }
        let parameter = map
            .get("parameter")
            .and_then(Value::as_str)
            .ok_or_else(payload_error)?;
        let equals = map.get("equals").ok_or_else(payload_error)?;
        if !is_name_token(parameter)
            || !(equals.is_string() || equals.is_i64() || equals.is_u64() || equals.is_boolean())
        {
            return Err(payload_error());
        }
        conditions.push(WorkflowCondition {
            parameter: parameter.to_string(),
            equals: equals.clone(),
        });
    }
    Ok(conditions)
}

fn load_run_row(
    conn: &Connection,
    project_id: &str,
    run_seq: i64,
) -> Result<Option<RawRunRow>, StorageError> {
    Ok(conn
        .query_row(
            &format!("{RUN_SELECT} WHERE project_id = ?1 AND run_seq = ?2"),
            params![project_id, run_seq],
            raw_run,
        )
        .optional()?)
}

fn load_run_by_key(
    conn: &Connection,
    project_id: &str,
    run_key: &str,
) -> Result<Option<RawRunRow>, StorageError> {
    Ok(conn
        .query_row(
            &format!("{RUN_SELECT} WHERE project_id = ?1 AND run_key = ?2"),
            params![project_id, run_key],
            raw_run,
        )
        .optional()?)
}

fn load_nodes(
    conn: &Connection,
    project_id: &str,
    run_seq: i64,
) -> Result<Vec<ExtensionWorkflowNodeRecord>, StorageError> {
    let mut stmt = conn.prepare(&format!(
        "{NODE_SELECT} WHERE project_id = ?1 AND run_seq = ?2 ORDER BY node_seq ASC"
    ))?;
    let raws = stmt
        .query_map(params![project_id, run_seq], raw_node)?
        .collect::<Result<Vec<_>, _>>()?;
    let nodes = raws
        .into_iter()
        .map(decode_node_row)
        .collect::<Result<Vec<_>, _>>()?;
    let mut ids = BTreeSet::new();
    for node in &nodes {
        if node.run_seq != run_seq
            || node.project_id != project_id
            || !ids.insert(node.node_id.clone())
        {
            return Err(payload_error());
        }
    }
    for node in &nodes {
        for dep in &node.depends_on {
            if dep == &node.node_id || !ids.contains(dep) {
                return Err(payload_error());
            }
        }
    }
    Ok(nodes)
}

fn load_node(
    conn: &Connection,
    project_id: &str,
    run_seq: i64,
    node_id: &str,
) -> Result<ExtensionWorkflowNodeRecord, StorageError> {
    load_nodes(conn, project_id, run_seq)?
        .into_iter()
        .find(|node| node.node_id == node_id)
        .ok_or_else(|| ext_error("extension_workflow_not_found"))
}

fn detail_from_rows(
    conn: &Connection,
    raw_run: RawRunRow,
) -> Result<ExtensionWorkflowRunDetail, StorageError> {
    let run = decode_run_row(conn, raw_run)?;
    let nodes = load_nodes(conn, &run.project_id, run.run_seq)?;
    let plan_json: String = conn.query_row(
        "SELECT plan_json FROM extension_workflow_runs WHERE project_id = ?1 AND run_seq = ?2",
        params![run.project_id, run.run_seq],
        |row| row.get(0),
    )?;
    let plan_nodes = plan_nodes_from_json(
        &plan_json,
        i64::from(run.max_concurrency),
        i64::try_from(run.budget_units_total).map_err(|_| payload_error())?,
    )?;
    if plan_nodes.len() != nodes.len() {
        return Err(payload_error());
    }
    for (plan, node) in plan_nodes.iter().zip(&nodes) {
        if node.node_id != plan.id
            || node.kind.as_str() != plan.kind
            || node.tool != plan.tool
            || node.operation != plan.operation
            || node.template != plan.template
            || node.depends_on != plan.depends_on
            || node.optional != plan.optional
            || i64::from(node.retries) != plan.retries
            || node.requires_approval != plan.requires_approval
            || node.checkpoint != plan.checkpoint
            || i64::from(node.budget_units) != plan.budget_units
        {
            return Err(payload_error());
        }
    }
    Ok(ExtensionWorkflowRunDetail { run, nodes })
}

impl Database {
    // -----------------------------------------------------------------------
    // Workflow templates
    // -----------------------------------------------------------------------

    pub fn register_extension_workflow_template(
        &mut self,
        request: &ExtensionWorkflowTemplateRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionWorkflowTemplateOutcome, StorageError> {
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
            refuse::<ExtensionWorkflowTemplateOutcome>(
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
        if workflow_entry_point(manifest).is_none() {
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
        let (_, canonical) = match canonical_workflow_definition(request.definition_json, redactor)
        {
            Ok(pair) => pair,
            Err(label) => return refusal(tx, label),
        };
        let digest = content_sha256(canonical.as_bytes());
        let existing = load_workflow_template_row(&tx, project_id, &install.record.extension_id)?;
        if let Some(raw) = existing {
            let record = decode_workflow_template_row(&tx, raw)?;
            let stored = workflow_template_text(&tx, record.workflow_seq)?;
            if record.install_seq == install.install_seq && stored == canonical {
                tx.commit()?;
                return Ok(ExtensionWorkflowTemplateOutcome {
                    record,
                    unchanged: true,
                });
            }
            tx.execute(
                "UPDATE extension_workflow_templates
                 SET install_seq = ?1, install_scope = ?2, version = ?3, definition_json = ?4,
                     definition_digest = ?5, registered_by = ?6, updated_at = ?7
                 WHERE workflow_seq = ?8",
                params![
                    install.install_seq,
                    install.record.install_scope.as_str(),
                    install.record.version,
                    canonical,
                    digest,
                    request.actor,
                    now,
                    record.workflow_seq
                ],
            )?;
            insert_audit(
                &tx,
                &AuditEntry {
                    project_id,
                    install_scope: install.record.install_scope,
                    extension_id: &install.record.extension_id,
                    version: &install.record.version,
                    decision: "workflow_register",
                    reason: "updated",
                    scope_kind: "",
                    scope_id: "",
                    actor: request.actor,
                    now,
                },
            )?;
            let raw = load_workflow_template_row(&tx, project_id, &install.record.extension_id)?
                .ok_or_else(payload_error)?;
            let record = decode_workflow_template_row(&tx, raw)?;
            tx.commit()?;
            return Ok(ExtensionWorkflowTemplateOutcome {
                record,
                unchanged: false,
            });
        }
        tx.execute(
            "INSERT INTO extension_workflow_templates
                (project_id, install_seq, install_scope, extension_id, version, definition_json,
                 definition_digest, registered_by, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                project_id,
                install.install_seq,
                install.record.install_scope.as_str(),
                install.record.extension_id,
                install.record.version,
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
                decision: "workflow_register",
                reason: "registered",
                scope_kind: "",
                scope_id: "",
                actor: request.actor,
                now,
            },
        )?;
        let raw = load_workflow_template_row(&tx, project_id, &install.record.extension_id)?
            .ok_or_else(payload_error)?;
        let record = decode_workflow_template_row(&tx, raw)?;
        tx.commit()?;
        Ok(ExtensionWorkflowTemplateOutcome {
            record,
            unchanged: false,
        })
    }

    pub fn get_extension_workflow_template(
        &self,
        project_id: &str,
        extension_id: &str,
    ) -> Result<ExtensionWorkflowTemplateRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        if !impkeeper_extensions::is_extension_id(extension_id) {
            return Err(ext_error("extension_identity"));
        }
        let raw = load_workflow_template_row(&self.conn, project_id, extension_id)?
            .ok_or_else(|| ext_error("extension_not_found"))?;
        decode_workflow_template_row(&self.conn, raw)
    }

    pub fn list_extension_workflow_templates(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionWorkflowTemplateRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        limit_ok(limit)?;
        let mut stmt = self.conn.prepare(&format!(
            "{WORKFLOW_TEMPLATE_SELECT} WHERE project_id = ?1 ORDER BY workflow_seq ASC LIMIT ?2"
        ))?;
        let raws = stmt
            .query_map(params![project_id, i64::from(limit)], raw_workflow_template)?
            .collect::<Result<Vec<_>, _>>()?;
        raws.into_iter()
            .map(|raw| decode_workflow_template_row(&self.conn, raw))
            .collect()
    }

    // -----------------------------------------------------------------------
    // Workflow runs
    // -----------------------------------------------------------------------

    /// Validates parameters, expands subworkflows and creates the durable WP05
    /// task plus run/node rows in one immediate transaction. A duplicate
    /// `run_key` with identical identity and parameters is idempotent.
    pub fn start_extension_workflow(
        &mut self,
        request: &ExtensionWorkflowStartRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionWorkflowStartOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_actor(request.actor)?;
        validate_key(&request.key)?;
        if !is_host_token(request.run_key, MAX_RUN_KEY_CHARS) {
            return Err(ext_error("extension_workflow_request"));
        }
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "actor": request.actor,
                "extension_id": request.key.extension_id,
                "version": request.key.version,
                "install_scope": request.key.scope.as_str(),
                "run_key": request.run_key,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let project_id = request.project_id;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(raw_run) = load_run_by_key(&tx, project_id, request.run_key)? {
            let existing = decode_run_row(&tx, raw_run)?;
            let template_row = load_workflow_template_row(&tx, project_id, &existing.extension_id)?
                .ok_or_else(|| ext_error("extension_workflow_conflict"))?;
            let template = decode_workflow_template_row(&tx, template_row)?;
            let resolved =
                resolve_workflow_parameters(&template.definition, request.parameters_json)
                    .map_err(|_| ext_error("extension_workflow_conflict"))?;
            if existing.extension_id == request.key.extension_id
                && existing.version == request.key.version
                && existing.parameters_digest == resolved.digest
            {
                let detail = detail_from_rows(
                    &tx,
                    load_run_row(&tx, project_id, existing.run_seq)?.ok_or_else(payload_error)?,
                )?;
                tx.commit()?;
                return Ok(ExtensionWorkflowStartOutcome {
                    detail,
                    unchanged: true,
                });
            }
            return Err(ext_error("extension_workflow_conflict"));
        }
        let install = require_install(&tx, project_id, &request.key)?;
        let refusal = |tx: Transaction<'_>, label: &'static str| {
            refuse::<ExtensionWorkflowStartOutcome>(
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
        if workflow_entry_point(manifest).is_none() {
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
        let template_row =
            match load_workflow_template_row(&tx, project_id, &install.record.extension_id)? {
                Some(raw) => raw,
                None => return refusal(tx, "extension_workflow_template_missing"),
            };
        let template = decode_workflow_template_row(&tx, template_row)?;
        if template.install_seq != install.install_seq || template.version != install.record.version
        {
            return refusal(tx, "extension_workflow_template_missing");
        }
        let resolved =
            match resolve_workflow_parameters(&template.definition, request.parameters_json) {
                Ok(resolved) => resolved,
                Err(error) => return refusal(tx, error.label()),
            };
        let parameters_value: Value =
            serde_json::from_str(&resolved.canonical_json).map_err(|_| payload_error())?;
        let parameter_payload = json!({
            "project_id": project_id,
            "actor": request.actor,
            "run_key": request.run_key,
            "parameters": parameters_value,
        });
        if redact_unchanged(redactor, &parameter_payload, "extension_redaction").is_err() {
            return refusal(tx, "extension_redaction");
        }
        let templates = match active_workflow_templates(&tx, project_id) {
            Ok(map) => map,
            Err(error) => {
                let label = match &error {
                    StorageError::Extension(label) => *label,
                    _ => "extension_workflow_subworkflow",
                };
                if label == "extension_payload" {
                    return Err(error);
                }
                return refusal(tx, label);
            }
        };
        let plan = match expand_workflow_plan(&template.definition, &templates) {
            Ok(plan) => plan,
            Err(error) => return refusal(tx, error.label()),
        };
        let plan_value = plan_to_value(&plan);
        let plan_json = canonical_json(&plan_value);
        if redact_unchanged(redactor, &plan_value, "extension_redaction").is_err() {
            return refusal(tx, "extension_redaction");
        }
        let definition_digest =
            content_sha256(workflow_template_text(&tx, template.workflow_seq)?.as_bytes());
        let task_id = format!(
            "extwf-{}",
            &content_sha256(format!("{project_id}\0{}", request.run_key).as_bytes())[..32]
        );
        if let Err(error) = insert_task_tx(&tx, project_id, &task_id, now, redactor) {
            return match error {
                StorageError::TaskAlreadyExists { .. } => {
                    refusal(tx, "extension_workflow_conflict")
                }
                other => Err(other),
            };
        }
        tx.execute(
            "INSERT INTO extension_workflow_runs
                (project_id, install_seq, install_scope, extension_id, version, run_key, task_id,
                 definition_digest, parameters_json, parameters_digest, plan_json,
                 max_concurrency, budget_units_total, budget_units_used, state, created_by,
                 created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 0, 'pending', ?14,
                     ?15, ?15)",
            params![
                project_id,
                install.install_seq,
                install.record.install_scope.as_str(),
                install.record.extension_id,
                install.record.version,
                request.run_key,
                task_id,
                definition_digest,
                resolved.canonical_json,
                resolved.digest,
                plan_json,
                i64::from(plan.max_concurrency),
                i64::try_from(plan.budget_units)
                    .map_err(|_| ext_error("extension_workflow_budget"))?,
                request.actor,
                now
            ],
        )?;
        let run_seq = tx.last_insert_rowid();
        // After the run row: it names the task's work type for historical ETA.
        crate::eta::recompute_eta_tx(&tx, project_id, &task_id, redactor, now)?;
        let parameter_map: BTreeMap<String, Value> =
            serde_json::from_str::<Value>(&resolved.canonical_json)
                .map_err(|_| payload_error())?
                .as_object()
                .map(|object| {
                    object
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                })
                .ok_or_else(payload_error)?;
        for node in &plan.nodes {
            let initial_state = if node
                .conditions
                .iter()
                .all(|condition| evaluate_condition(condition, &parameter_map))
            {
                "pending"
            } else {
                "skipped_condition"
            };
            let depends_json = canonical_json(&json!(node.depends_on));
            let conditions_json = canonical_json(&json!(
                node.conditions
                    .iter()
                    .map(|condition| json!({
                        "parameter": condition.parameter,
                        "equals": condition.equals,
                    }))
                    .collect::<Vec<_>>()
            ));
            tx.execute(
                "INSERT INTO extension_workflow_nodes
                    (run_seq, project_id, node_id, kind, tool, operation, template,
                     depends_on_json, conditions_json, optional, retries, requires_approval,
                     checkpoint, budget_units, state, attempts, last_reason, evidence_digest,
                     updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, 0,
                         ?16, '', ?17)",
                params![
                    run_seq,
                    project_id,
                    node.id,
                    node.kind.as_str(),
                    node.tool.clone().unwrap_or_default(),
                    node.operation.clone().unwrap_or_default(),
                    node.template.clone().unwrap_or_default(),
                    depends_json,
                    conditions_json,
                    i64::from(node.optional),
                    i64::from(node.retries),
                    i64::from(node.requires_approval),
                    i64::from(node.checkpoint),
                    i64::from(node.budget_units),
                    initial_state,
                    if initial_state == "skipped_condition" {
                        "condition_false"
                    } else {
                        ""
                    },
                    now
                ],
            )?;
        }
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope: install.record.install_scope,
                extension_id: &install.record.extension_id,
                version: &install.record.version,
                decision: "workflow_start",
                reason: "started",
                scope_kind: "",
                scope_id: "",
                actor: request.actor,
                now,
            },
        )?;
        // Record an initial workflow checkpoint at step 0 inside the same
        // transaction so the durable task can resume after an approval wait
        // under the existing checkpoint-gated resume rule.
        let task_row = load_task(&tx, project_id, &task_id)?;
        save_checkpoint_tx(
            &tx,
            project_id,
            &task_id,
            &task_row,
            0,
            &json!({"extension_workflow": {"run_seq": run_seq, "started": true}}),
            clock,
            redactor,
        )?;
        let raw = load_run_row(&tx, project_id, run_seq)?.ok_or_else(payload_error)?;
        let detail = detail_from_rows(&tx, raw)?;
        tx.commit()?;
        Ok(ExtensionWorkflowStartOutcome {
            detail,
            unchanged: false,
        })
    }

    pub fn get_extension_workflow_run(
        &self,
        project_id: &str,
        run_seq: i64,
    ) -> Result<ExtensionWorkflowRunDetail, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        if run_seq <= 0 {
            return Err(ext_error("extension_workflow_not_found"));
        }
        let raw = load_run_row(&self.conn, project_id, run_seq)?
            .ok_or_else(|| ext_error("extension_workflow_not_found"))?;
        detail_from_rows(&self.conn, raw)
    }

    pub fn list_extension_workflow_runs(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionWorkflowRunRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        limit_ok(limit)?;
        let mut stmt = self.conn.prepare(&format!(
            "{RUN_SELECT} WHERE project_id = ?1 ORDER BY run_seq ASC LIMIT ?2"
        ))?;
        let raws = stmt
            .query_map(params![project_id, i64::from(limit)], raw_run)?
            .collect::<Result<Vec<_>, _>>()?;
        raws.into_iter()
            .map(|raw| decode_run_row(&self.conn, raw))
            .collect()
    }

    pub fn list_extension_workflow_node_attempts(
        &self,
        project_id: &str,
        run_seq: i64,
        limit: u32,
    ) -> Result<Vec<ExtensionWorkflowNodeAttemptRecord>, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(project_id)?;
        limit_ok(limit)?;
        if run_seq <= 0 {
            return Err(ext_error("extension_workflow_not_found"));
        }
        let exists = load_run_row(&self.conn, project_id, run_seq)?.is_some();
        if !exists {
            return Err(ext_error("extension_workflow_not_found"));
        }
        let run_nodes = load_nodes(&self.conn, project_id, run_seq)?;
        let node_map: BTreeMap<&str, &ExtensionWorkflowNodeRecord> = run_nodes
            .iter()
            .map(|node| (node.node_id.as_str(), node))
            .collect();
        let mut stmt = self.conn.prepare(
            "SELECT attempt_seq, node_seq, run_seq, project_id, node_id, attempt, outcome,
                    reason, evidence_digest, actor, created_at
             FROM extension_workflow_node_attempts
             WHERE project_id = ?1 AND run_seq = ?2 ORDER BY attempt_seq ASC LIMIT ?3",
        )?;
        let mut rows = stmt.query(params![project_id, run_seq, i64::from(limit)])?;
        let mut records = Vec::new();
        while let Some(row) = rows.next()? {
            let record = ExtensionWorkflowNodeAttemptRecord {
                attempt_seq: row.get(0)?,
                node_seq: row.get(1)?,
                run_seq: row.get(2)?,
                project_id: row.get(3)?,
                node_id: row.get(4)?,
                attempt: u32::try_from(row.get::<_, i64>(5)?).map_err(|_| payload_error())?,
                outcome: row.get(6)?,
                reason: row.get(7)?,
                evidence_digest: row.get(8)?,
                actor: row.get(9)?,
                created_at: row.get(10)?,
            };
            let Some(node) = node_map.get(record.node_id.as_str()) else {
                return Err(payload_error());
            };
            if !is_expanded_node_id(&record.node_id)
                || record.attempt_seq <= 0
                || record.run_seq != run_seq
                || record.project_id != project_id
                || record.node_seq != node.node_seq
                || record.attempt == 0
                || record.attempt > node.attempts
                || record.attempt > MAX_WORKFLOW_ATTEMPTS
                || !impkeeper_extensions::ATTEMPT_OUTCOMES.contains(&record.outcome.as_str())
                || !is_name_token(&record.reason)
                || !is_host_token(&record.actor, MAX_EXTENSION_ACTOR_CHARS)
                || validate_attempt_outcome(
                    &record.outcome,
                    &record.reason,
                    &record.evidence_digest,
                )
                .is_err()
            {
                return Err(payload_error());
            }
            records.push(record);
        }
        Ok(records)
    }

    /// Read-only preflight of one node dispatch, evaluated with the same
    /// request validation, lease fence and eligibility order as
    /// `dispatch_extension_workflow_node`. It writes no node state, audit row
    /// or budget unit; the dispatch transaction re-checks every fence.
    pub fn preflight_extension_workflow_node_dispatch(
        &self,
        request: &ExtensionWorkflowDispatchRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionWorkflowDispatchPreflight, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_actor(request.actor)?;
        if !is_expanded_node_id(request.node_id)
            || !is_host_token(request.owner, MAX_EXTENSION_ACTOR_CHARS)
            || request.run_seq <= 0
        {
            return Err(ext_error("extension_workflow_request"));
        }
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "actor": request.actor,
                "run_seq": request.run_seq,
                "node_id": request.node_id,
                "owner": request.owner,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let project_id = request.project_id;
        let raw_run = load_run_row(&self.conn, project_id, request.run_seq)?
            .ok_or_else(|| ext_error("extension_workflow_not_found"))?;
        let run = decode_run_row(&self.conn, raw_run)?;
        let nodes = load_nodes(&self.conn, project_id, run.run_seq)?;
        let node = nodes
            .iter()
            .find(|node| node.node_id == request.node_id)
            .cloned()
            .ok_or_else(|| ext_error("extension_workflow_not_found"))?;
        let task = load_task(&self.conn, project_id, &run.task_id)?;
        let lease_raw = self
            .conn
            .query_row(
                "SELECT owner, lease_epoch, expires_at FROM task_leases WHERE task_id = ?1",
                params![run.task_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((lease_owner, lease_epoch, expires_at)) = lease_raw else {
            return Err(ext_error("extension_workflow_lease"));
        };
        if task.status != TaskStatus::Running
            || task.version != request.expected_task_version
            || task.lease_epoch != request.lease_epoch
            || lease_owner != request.owner
            || lease_epoch != i64::from(request.lease_epoch)
            || now >= expires_at
        {
            return Err(ext_error("extension_workflow_lease"));
        }
        if node.state == "dispatched" {
            return Ok(ExtensionWorkflowDispatchPreflight::Blocked);
        }
        if is_terminal_node_state(&node.state) {
            return Err(ext_error("extension_workflow_conflict"));
        }
        if node.state == "waiting_approval" && !request.approval_cleared {
            return Ok(ExtensionWorkflowDispatchPreflight::Blocked);
        }
        let states: BTreeMap<&str, &str> = nodes
            .iter()
            .map(|candidate| (candidate.node_id.as_str(), candidate.state.as_str()))
            .collect();
        let mut dependency_blocked = false;
        let mut dependency_pending = false;
        for dep in &node.depends_on {
            let Some(state) = states.get(dep.as_str()) else {
                return Err(payload_error());
            };
            if node_blocks_dependency(state) {
                dependency_blocked = true;
            } else if !is_terminal_node_state(state) {
                dependency_pending = true;
            }
        }
        if dependency_blocked || dependency_pending {
            return Ok(ExtensionWorkflowDispatchPreflight::Blocked);
        }
        let parameters = load_parameters(&run.parameters_json)?;
        if node
            .conditions
            .iter()
            .any(|condition| !evaluate_condition(condition, &parameters))
        {
            return Ok(ExtensionWorkflowDispatchPreflight::Blocked);
        }
        if node.requires_approval && !request.approval_cleared {
            return Ok(ExtensionWorkflowDispatchPreflight::Blocked);
        }
        let remaining = run.budget_units_total.saturating_sub(run.budget_units_used);
        if u64::from(node.budget_units) > remaining {
            return Ok(ExtensionWorkflowDispatchPreflight::Blocked);
        }
        let in_flight = nodes
            .iter()
            .filter(|candidate| candidate.state == "dispatched")
            .count();
        if in_flight >= usize::try_from(run.max_concurrency).map_err(|_| payload_error())? {
            return Ok(ExtensionWorkflowDispatchPreflight::Blocked);
        }
        let attempt = node.attempts + 1;
        if attempt > node.retries + 1 || attempt > MAX_WORKFLOW_ATTEMPTS {
            return Err(ext_error("extension_workflow_conflict"));
        }
        Ok(ExtensionWorkflowDispatchPreflight::Dispatchable { attempt })
    }

    pub fn dispatch_extension_workflow_node(
        &mut self,
        request: &ExtensionWorkflowDispatchRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionWorkflowDispatchOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_actor(request.actor)?;
        if !is_expanded_node_id(request.node_id)
            || !is_host_token(request.owner, MAX_EXTENSION_ACTOR_CHARS)
            || request.run_seq <= 0
        {
            return Err(ext_error("extension_workflow_request"));
        }
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "actor": request.actor,
                "run_seq": request.run_seq,
                "node_id": request.node_id,
                "owner": request.owner,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let project_id = request.project_id;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let raw_run = load_run_row(&tx, project_id, request.run_seq)?
            .ok_or_else(|| ext_error("extension_workflow_not_found"))?;
        let run = decode_run_row(&tx, raw_run)?;
        let nodes = load_nodes(&tx, project_id, run.run_seq)?;
        let node = nodes
            .iter()
            .find(|node| node.node_id == request.node_id)
            .cloned()
            .ok_or_else(|| ext_error("extension_workflow_not_found"))?;
        // The run's durable task must be the currently claimed, unexpired
        // lease held by the calling owner.
        let task = load_task(&tx, project_id, &run.task_id)?;
        let lease_raw = tx
            .query_row(
                "SELECT owner, lease_epoch, expires_at FROM task_leases WHERE task_id = ?1",
                params![run.task_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((lease_owner, lease_epoch, expires_at)) = lease_raw else {
            return Err(ext_error("extension_workflow_lease"));
        };
        if task.status != TaskStatus::Running
            || task.version != request.expected_task_version
            || task.lease_epoch != request.lease_epoch
            || lease_owner != request.owner
            || lease_epoch != i64::from(request.lease_epoch)
            || now >= expires_at
        {
            return Err(ext_error("extension_workflow_lease"));
        }
        if node.state == "dispatched" {
            tx.commit()?;
            return Ok(ExtensionWorkflowDispatchOutcome {
                outcome: "already_dispatched".to_string(),
                reason: "already_dispatched".to_string(),
                attempt: Some(node.attempts),
                node,
            });
        }
        if is_terminal_node_state(&node.state) {
            return Err(ext_error("extension_workflow_conflict"));
        }
        if node.state == "waiting_approval" && !request.approval_cleared {
            tx.commit()?;
            return Ok(ExtensionWorkflowDispatchOutcome {
                outcome: "waiting_approval".to_string(),
                reason: node.last_reason.clone(),
                attempt: None,
                node,
            });
        }
        // Dependency readiness and propagation (evaluated before conditions).
        let states: BTreeMap<&str, &str> = nodes
            .iter()
            .map(|candidate| (candidate.node_id.as_str(), candidate.state.as_str()))
            .collect();
        let mut dependency_blocked = false;
        let mut dependency_pending = false;
        for dep in &node.depends_on {
            let Some(state) = states.get(dep.as_str()) else {
                return Err(payload_error());
            };
            if node_blocks_dependency(state) {
                dependency_blocked = true;
            } else if !is_terminal_node_state(state) {
                dependency_pending = true;
            }
        }
        if dependency_blocked {
            tx.execute(
                "UPDATE extension_workflow_nodes
                 SET state = 'skipped_dependency_failed', last_reason = 'dependency_failed',
                     updated_at = ?1
                 WHERE node_seq = ?2",
                params![now, node.node_seq],
            )?;
            insert_audit(
                &tx,
                &AuditEntry {
                    project_id,
                    install_scope: install_scope_from_seq(&tx, project_id, run.install_seq)?,
                    extension_id: &run.extension_id,
                    version: &run.version,
                    decision: "workflow_dispatch",
                    reason: "skipped_dependency_failed",
                    scope_kind: "project",
                    scope_id: project_id,
                    actor: request.actor,
                    now,
                },
            )?;
            tx.commit()?;
            let node = load_node(&self.conn, project_id, run.run_seq, request.node_id)?;
            return Ok(ExtensionWorkflowDispatchOutcome {
                outcome: "skipped_dependency_failed".to_string(),
                reason: "dependency_failed".to_string(),
                node,
                attempt: None,
            });
        }
        if dependency_pending {
            tx.commit()?;
            return Ok(ExtensionWorkflowDispatchOutcome {
                outcome: "not_ready".to_string(),
                reason: "dependency_pending".to_string(),
                node,
                attempt: None,
            });
        }
        let parameters = load_parameters(&run.parameters_json)?;
        if node
            .conditions
            .iter()
            .any(|condition| !evaluate_condition(condition, &parameters))
        {
            tx.execute(
                "UPDATE extension_workflow_nodes
                 SET state = 'skipped_condition', last_reason = 'condition_false',
                     updated_at = ?1
                 WHERE node_seq = ?2",
                params![now, node.node_seq],
            )?;
            insert_audit(
                &tx,
                &AuditEntry {
                    project_id,
                    install_scope: install_scope_from_seq(&tx, project_id, run.install_seq)?,
                    extension_id: &run.extension_id,
                    version: &run.version,
                    decision: "workflow_dispatch",
                    reason: "skipped_condition",
                    scope_kind: "project",
                    scope_id: project_id,
                    actor: request.actor,
                    now,
                },
            )?;
            tx.commit()?;
            let node = load_node(&self.conn, project_id, run.run_seq, request.node_id)?;
            return Ok(ExtensionWorkflowDispatchOutcome {
                outcome: "skipped_condition".to_string(),
                reason: "condition_false".to_string(),
                node,
                attempt: None,
            });
        }
        if node.requires_approval && !request.approval_cleared {
            tx.commit()?;
            return Ok(ExtensionWorkflowDispatchOutcome {
                outcome: "approval_required".to_string(),
                reason: "approval_required".to_string(),
                attempt: None,
                node,
            });
        }
        let remaining = run.budget_units_total.saturating_sub(run.budget_units_used);
        if u64::from(node.budget_units) > remaining {
            tx.execute(
                "UPDATE extension_workflow_nodes
                 SET state = 'skipped_budget', last_reason = 'budget_exhausted',
                     updated_at = ?1
                 WHERE node_seq = ?2",
                params![now, node.node_seq],
            )?;
            insert_audit(
                &tx,
                &AuditEntry {
                    project_id,
                    install_scope: install_scope_from_seq(&tx, project_id, run.install_seq)?,
                    extension_id: &run.extension_id,
                    version: &run.version,
                    decision: "workflow_dispatch",
                    reason: "skipped_budget",
                    scope_kind: "project",
                    scope_id: project_id,
                    actor: request.actor,
                    now,
                },
            )?;
            tx.commit()?;
            let node = load_node(&self.conn, project_id, run.run_seq, request.node_id)?;
            return Ok(ExtensionWorkflowDispatchOutcome {
                outcome: "skipped_budget".to_string(),
                reason: "budget_exhausted".to_string(),
                node,
                attempt: None,
            });
        }
        let in_flight = nodes
            .iter()
            .filter(|candidate| candidate.state == "dispatched")
            .count();
        if in_flight >= usize::try_from(run.max_concurrency).map_err(|_| payload_error())? {
            tx.commit()?;
            return Ok(ExtensionWorkflowDispatchOutcome {
                outcome: "concurrency_limited".to_string(),
                reason: "max_concurrency".to_string(),
                node,
                attempt: None,
            });
        }
        let attempt = node.attempts + 1;
        if attempt > node.retries + 1 || attempt > MAX_WORKFLOW_ATTEMPTS {
            return Err(ext_error("extension_workflow_conflict"));
        }
        let new_used = run.budget_units_used + u64::from(node.budget_units);
        tx.execute(
            "UPDATE extension_workflow_nodes
             SET state = 'dispatched', attempts = ?1, last_reason = '', updated_at = ?2
             WHERE node_seq = ?3",
            params![i64::from(attempt), now, node.node_seq],
        )?;
        tx.execute(
            "UPDATE extension_workflow_runs
             SET budget_units_used = ?1, state = 'running', updated_at = ?2
             WHERE run_seq = ?3",
            params![
                i64::try_from(new_used).map_err(|_| ext_error("extension_workflow_budget"))?,
                now,
                run.run_seq
            ],
        )?;
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope: install_scope_from_seq(&tx, project_id, run.install_seq)?,
                extension_id: &run.extension_id,
                version: &run.version,
                decision: "workflow_dispatch",
                reason: "dispatched",
                scope_kind: "project",
                scope_id: project_id,
                actor: request.actor,
                now,
            },
        )?;
        tx.commit()?;
        let node = load_node(&self.conn, project_id, run.run_seq, request.node_id)?;
        Ok(ExtensionWorkflowDispatchOutcome {
            outcome: "dispatched".to_string(),
            reason: "dispatched".to_string(),
            attempt: Some(attempt),
            node,
        })
    }

    /// Commits the result of one dispatched node attempt: attempt history row,
    /// node state/retry transition, dependency-failure propagation, the
    /// existing WP05 checkpoint for checkpoint nodes and the run state.
    pub fn finish_extension_workflow_node(
        &mut self,
        request: &ExtensionWorkflowNodeFinishRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionWorkflowNodeFinishOutcome, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_actor(request.actor)?;
        if !is_expanded_node_id(request.node_id)
            || !is_host_token(request.owner, MAX_EXTENSION_ACTOR_CHARS)
            || request.run_seq <= 0
        {
            return Err(ext_error("extension_workflow_request"));
        }
        validate_attempt_outcome(request.outcome, request.reason, request.evidence_digest)
            .map_err(pure_error)?;
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "actor": request.actor,
                "run_seq": request.run_seq,
                "node_id": request.node_id,
                "owner": request.owner,
                "outcome": request.outcome,
                "reason": request.reason,
                "evidence_digest": request.evidence_digest,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let project_id = request.project_id;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let raw_run = load_run_row(&tx, project_id, request.run_seq)?
            .ok_or_else(|| ext_error("extension_workflow_not_found"))?;
        let run = decode_run_row(&tx, raw_run)?;
        let nodes = load_nodes(&tx, project_id, run.run_seq)?;
        let node = nodes
            .iter()
            .find(|node| node.node_id == request.node_id)
            .cloned()
            .ok_or_else(|| ext_error("extension_workflow_not_found"))?;
        if node.state != "dispatched" || node.attempts != request.attempt {
            return Err(ext_error("extension_workflow_conflict"));
        }
        let task = load_task(&tx, project_id, &run.task_id)?;
        let lease_raw = tx
            .query_row(
                "SELECT owner, lease_epoch, expires_at FROM task_leases WHERE task_id = ?1",
                params![run.task_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((lease_owner, lease_epoch, expires_at)) = lease_raw else {
            return Err(ext_error("extension_workflow_lease"));
        };
        if task.status != TaskStatus::Running
            || task.version != request.expected_task_version
            || task.lease_epoch != request.lease_epoch
            || lease_owner != request.owner
            || lease_epoch != i64::from(request.lease_epoch)
            || now >= expires_at
        {
            return Err(ext_error("extension_workflow_lease"));
        }
        let writes_checkpoint = node.checkpoint && request.outcome == "completed";
        tx.execute(
            "INSERT INTO extension_workflow_node_attempts
                (node_seq, run_seq, project_id, node_id, attempt, outcome, reason,
                 evidence_digest, actor, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                node.node_seq,
                run.run_seq,
                project_id,
                node.node_id,
                i64::from(request.attempt),
                request.outcome,
                request.reason,
                request.evidence_digest,
                request.actor,
                now
            ],
        )?;
        let new_state = match request.outcome {
            "completed" => "completed",
            "cancelled" => "cancelled",
            "denied" => {
                if node.optional {
                    "failed_optional"
                } else {
                    "denied"
                }
            }
            "failed" | "timed_out" => {
                if request.attempt <= node.retries {
                    "pending_retry"
                } else if node.optional {
                    "failed_optional"
                } else {
                    "failed"
                }
            }
            _ => return Err(ext_error("extension_workflow_outcome")),
        };
        let evidence_digest = if request.outcome == "completed" {
            request.evidence_digest
        } else {
            ""
        };
        tx.execute(
            "UPDATE extension_workflow_nodes
             SET state = ?1, last_reason = ?2, evidence_digest = ?3, updated_at = ?4
             WHERE node_seq = ?5",
            params![
                new_state,
                request.reason,
                evidence_digest,
                now,
                node.node_seq
            ],
        )?;
        let mut current_states: BTreeMap<String, String> = nodes
            .iter()
            .map(|candidate| (candidate.node_id.clone(), candidate.state.clone()))
            .collect();
        current_states.insert(node.node_id.clone(), new_state.to_string());
        if matches!(new_state, "failed" | "denied" | "cancelled") {
            let mut queue: VecDeque<String> = VecDeque::new();
            queue.push_back(node.node_id.clone());
            while let Some(failed_id) = queue.pop_front() {
                for candidate in &nodes {
                    let already = matches!(
                        current_states.get(&candidate.node_id).map(String::as_str),
                        Some("skipped_dependency_failed")
                    );
                    if !already
                        && matches!(
                            current_states.get(&candidate.node_id).map(String::as_str),
                            Some("pending" | "pending_retry" | "waiting_approval")
                        )
                        && candidate.depends_on.iter().any(|dep| dep == &failed_id)
                    {
                        current_states.insert(
                            candidate.node_id.clone(),
                            "skipped_dependency_failed".to_string(),
                        );
                        tx.execute(
                            "UPDATE extension_workflow_nodes
                             SET state = 'skipped_dependency_failed',
                                 last_reason = 'dependency_failed', updated_at = ?1
                             WHERE node_seq = ?2",
                            params![now, candidate.node_seq],
                        )?;
                        queue.push_back(candidate.node_id.clone());
                    }
                }
            }
        }
        let mut checkpoint_written = false;
        if writes_checkpoint {
            let checkpoint_state = json!({
                "extension_workflow": {
                    "run_seq": run.run_seq,
                    "node_id": node.node_id,
                    "attempt": request.attempt,
                    "outcome": request.outcome,
                    "evidence_digest": request.evidence_digest,
                }
            });
            save_checkpoint_tx(
                &tx,
                project_id,
                &run.task_id,
                &task,
                task.step + 1,
                &checkpoint_state,
                clock,
                redactor,
            )?;
            checkpoint_written = true;
        }
        let run_state: Option<String> = tx
            .query_row(
                "SELECT state FROM extension_workflow_runs WHERE run_seq = ?1",
                params![run.run_seq],
                |row| row.get(0),
            )
            .optional()?;
        let next_run_state = if current_states
            .values()
            .any(|state| state == "waiting_approval")
        {
            "waiting_approval"
        } else if matches!(
            run_state.as_deref(),
            Some("pending" | "waiting_approval" | "running")
        ) {
            "running"
        } else {
            run.state.as_str()
        };
        tx.execute(
            "UPDATE extension_workflow_runs SET state = ?1, updated_at = ?2 WHERE run_seq = ?3",
            params![next_run_state, now, run.run_seq],
        )?;
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope: install_scope_from_seq(&tx, project_id, run.install_seq)?,
                extension_id: &run.extension_id,
                version: &run.version,
                decision: "workflow_node",
                reason: request.reason,
                scope_kind: "project",
                scope_id: project_id,
                actor: request.actor,
                now,
            },
        )?;
        tx.commit()?;
        let node = load_node(&self.conn, project_id, run.run_seq, request.node_id)?;
        Ok(ExtensionWorkflowNodeFinishOutcome {
            node,
            checkpoint_written,
        })
    }

    /// Marks a node as waiting for the durable task's approval wait. The
    /// orchestrator moves the task through `mark_waiting(WaitReason::Approval)`
    /// in the same trusted-host call.
    pub fn mark_extension_workflow_waiting(
        &mut self,
        request: &ExtensionWorkflowWaitRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionWorkflowNodeRecord, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_actor(request.actor)?;
        if !is_expanded_node_id(request.node_id) || !is_name_token(request.reason) {
            return Err(ext_error("extension_workflow_request"));
        }
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "actor": request.actor,
                "run_seq": request.run_seq,
                "node_id": request.node_id,
                "reason": request.reason,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let project_id = request.project_id;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let raw_run = load_run_row(&tx, project_id, request.run_seq)?
            .ok_or_else(|| ext_error("extension_workflow_not_found"))?;
        let run = decode_run_row(&tx, raw_run)?;
        let node = load_node(&tx, project_id, run.run_seq, request.node_id)?;
        if !matches!(
            node.state.as_str(),
            "pending" | "pending_retry" | "waiting_approval"
        ) {
            return Err(ext_error("extension_workflow_conflict"));
        }
        tx.execute(
            "UPDATE extension_workflow_nodes
             SET state = 'waiting_approval', last_reason = ?1, updated_at = ?2
             WHERE node_seq = ?3",
            params![request.reason, now, node.node_seq],
        )?;
        tx.execute(
            "UPDATE extension_workflow_runs
             SET state = 'waiting_approval', updated_at = ?1
             WHERE run_seq = ?2",
            params![now, run.run_seq],
        )?;
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope: install_scope_from_seq(&tx, project_id, run.install_seq)?,
                extension_id: &run.extension_id,
                version: &run.version,
                decision: "workflow_wait",
                reason: request.reason,
                scope_kind: "project",
                scope_id: project_id,
                actor: request.actor,
                now,
            },
        )?;
        tx.commit()?;
        load_node(&self.conn, project_id, run.run_seq, request.node_id)
    }

    /// Cancels a workflow run: undispatched nodes whose dependencies failed or
    /// were cancelled become `skipped_dependency_failed` first, the remaining
    /// undispatched nodes become `skipped_cancelled`, in-flight nodes stay
    /// `dispatched` for their hosts to finish. No provider or process call.
    pub fn cancel_extension_workflow_run(
        &mut self,
        request: &ExtensionWorkflowFinalizeRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionWorkflowRunDetail, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_actor(request.actor)?;
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "actor": request.actor,
                "run_seq": request.run_seq,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let project_id = request.project_id;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let raw_run = load_run_row(&tx, project_id, request.run_seq)?
            .ok_or_else(|| ext_error("extension_workflow_not_found"))?;
        let run = decode_run_row(&tx, raw_run)?;
        if impkeeper_extensions::is_terminal_run_state(&run.state) {
            if run.state == "cancelled" {
                tx.commit()?;
                return self.get_extension_workflow_run(project_id, run.run_seq);
            }
            return Err(ext_error("extension_workflow_conflict"));
        }
        let nodes = load_nodes(&tx, project_id, run.run_seq)?;
        let mut states: BTreeMap<String, String> = nodes
            .iter()
            .map(|node| (node.node_id.clone(), node.state.clone()))
            .collect();
        let cancelled = ["cancelled".to_string(), "skipped_cancelled".to_string()];
        let failed_blocked = [
            "failed".to_string(),
            "denied".to_string(),
            "skipped_dependency_failed".to_string(),
            "skipped_budget".to_string(),
        ];
        let mut queue: VecDeque<String> = nodes
            .iter()
            .filter(|node| cancelled.contains(&node.state) || failed_blocked.contains(&node.state))
            .map(|node| node.node_id.clone())
            .collect();
        while let Some(source) = queue.pop_front() {
            for node in &nodes {
                let Some(state) = states.get(&node.node_id) else {
                    continue;
                };
                if matches!(
                    state.as_str(),
                    "pending" | "pending_retry" | "waiting_approval"
                ) && node.depends_on.iter().any(|dep| dep == &source)
                {
                    states.insert(
                        node.node_id.clone(),
                        "skipped_dependency_failed".to_string(),
                    );
                    tx.execute(
                        "UPDATE extension_workflow_nodes
                         SET state = 'skipped_dependency_failed',
                             last_reason = 'dependency_failed', updated_at = ?1
                         WHERE node_seq = ?2",
                        params![now, node.node_seq],
                    )?;
                    queue.push_back(node.node_id.clone());
                }
            }
        }
        for node in &nodes {
            let state = states.get(&node.node_id).map(String::as_str);
            if matches!(
                state,
                Some("pending" | "pending_retry" | "waiting_approval")
            ) {
                states.insert(node.node_id.clone(), "skipped_cancelled".to_string());
                tx.execute(
                    "UPDATE extension_workflow_nodes
                     SET state = 'skipped_cancelled', last_reason = 'cancelled', updated_at = ?1
                     WHERE node_seq = ?2",
                    params![now, node.node_seq],
                )?;
            }
        }
        let any_dispatched = states.values().any(|state| state == "dispatched");
        let all_terminal = states.values().all(|state| is_terminal_node_state(state));
        let next_state = if all_terminal {
            Some("cancelled")
        } else if any_dispatched {
            None
        } else {
            Some("cancelled")
        };
        if let Some(next_state) = next_state {
            tx.execute(
                "UPDATE extension_workflow_runs SET state = ?1, updated_at = ?2 WHERE run_seq = ?3",
                params![next_state, now, run.run_seq],
            )?;
        } else if matches!(run.state.as_str(), "pending" | "waiting_approval") {
            tx.execute(
                "UPDATE extension_workflow_runs SET state = 'running', updated_at = ?1
                 WHERE run_seq = ?2",
                params![now, run.run_seq],
            )?;
        }
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope: install_scope_from_seq(&tx, project_id, run.install_seq)?,
                extension_id: &run.extension_id,
                version: &run.version,
                decision: "workflow_cancel",
                reason: "cancelled",
                scope_kind: "project",
                scope_id: project_id,
                actor: request.actor,
                now,
            },
        )?;
        tx.commit()?;
        let raw = load_run_row(&self.conn, project_id, run.run_seq)?.ok_or_else(payload_error)?;
        detail_from_rows(&self.conn, raw)
    }

    /// Finalizes a run whose nodes are all terminal: applies the fixed outcome
    /// precedence, records the terminal run state and one `workflow_finish`
    /// audit row. Repeating it with the same outcome is idempotent.
    pub fn finalize_extension_workflow_run(
        &mut self,
        request: &ExtensionWorkflowFinalizeRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionWorkflowRunDetail, StorageError> {
        require_extension_schema(&self.conn)?;
        validate_project(request.project_id)?;
        validate_actor(request.actor)?;
        redact_unchanged(
            redactor,
            &json!({
                "project_id": request.project_id,
                "actor": request.actor,
                "run_seq": request.run_seq,
            }),
            "extension_redaction",
        )?;
        let now = clock.now_unix_seconds();
        let project_id = request.project_id;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let raw_run = load_run_row(&tx, project_id, request.run_seq)?
            .ok_or_else(|| ext_error("extension_workflow_not_found"))?;
        let run = decode_run_row(&tx, raw_run)?;
        let nodes = load_nodes(&tx, project_id, run.run_seq)?;
        let states: Vec<String> = nodes.iter().map(|node| node.state.clone()).collect();
        if !states.iter().all(|state| is_terminal_node_state(state)) {
            return Err(ext_error("extension_workflow_incomplete"));
        }
        let outcome = workflow_outcome(&states);
        let terminal_run = matches!(
            run.state.as_str(),
            "completed" | "failed" | "cancelled" | "budget_exhausted"
        );
        if terminal_run {
            if run.state == outcome {
                tx.commit()?;
                return Ok(ExtensionWorkflowRunDetail { run, nodes });
            }
            return Err(ext_error("extension_workflow_conflict"));
        }
        tx.execute(
            "UPDATE extension_workflow_runs SET state = ?1, updated_at = ?2 WHERE run_seq = ?3",
            params![outcome, now, run.run_seq],
        )?;
        insert_audit(
            &tx,
            &AuditEntry {
                project_id,
                install_scope: install_scope_from_seq(&tx, project_id, run.install_seq)?,
                extension_id: &run.extension_id,
                version: &run.version,
                decision: "workflow_finish",
                reason: outcome,
                scope_kind: "",
                scope_id: "",
                actor: request.actor,
                now,
            },
        )?;
        tx.commit()?;
        let raw = load_run_row(&self.conn, project_id, run.run_seq)?.ok_or_else(payload_error)?;
        detail_from_rows(&self.conn, raw)
    }
}

fn install_scope_from_seq(
    conn: &Connection,
    project_id: &str,
    install_seq: i64,
) -> Result<impkeeper_extensions::InstallScope, StorageError> {
    let install = load_install_by_seq(conn, project_id, install_seq)?.ok_or_else(payload_error)?;
    Ok(install.record.install_scope)
}

fn load_parameters(parameters_json: &str) -> Result<BTreeMap<String, Value>, StorageError> {
    let value: Value = serde_json::from_str(parameters_json).map_err(|_| payload_error())?;
    let object = value.as_object().ok_or_else(payload_error)?;
    Ok(object
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workflow_evidence_domain_keeps_the_legacy_synapbench_prefix() {
        // The digest domain is persisted input; renaming it would change every
        // pre-rename workflow evidence digest.
        assert_eq!(
            WORKFLOW_EVIDENCE_DOMAIN,
            "synapbench-extension-workflow-evidence-v1"
        );
    }
}
