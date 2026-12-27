//! Durable per-task impact ledger and runtime impact-budget admission: counts
//! derive only from durable rows, an over-budget action parks the task in the
//! visible `budget` wait and binds one pending WP02 approval to the exact
//! action, and an approved one-time approval is consumed inside the same
//! IMMEDIATE transaction as the committed ledger rows and events.

use std::collections::BTreeSet;

use impkeeper_core::DB_SCHEMA_VERSION;
use impkeeper_core::clock::Clock;
use impkeeper_core::event::EventType;
use impkeeper_core::impact::{
    ImpactBound, ImpactBudget, ImpactCounts, ImpactDeclaration, ImpactEvaluation, ImpactValueKind,
    evaluate_impact_sets, impact_exceeded, is_valid_action_id, is_valid_impact_value,
};
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::approvals::{
    APPROVALS_CONFLICT_LABEL, ApprovalRecord, ApprovalRecordStatus, get_approval_record_tx,
    has_approvals_schema, insert_pending_approval_tx, update_approval_record_tx,
};
use crate::db::{Database, Task, insert_event_tx, load_task};
use crate::error::StorageError;
use crate::orchestrator::{
    LeaseProof, column_exists, load_lease_tx, table_exists, validate_owner, validate_token,
};

/// Fixed fail-closed schema label for the impact-budget boundary.
pub const IMPACT_BUDGET_SCHEMA_REASON: &str = "impact_budget_schema";
/// Canonical WP02 approval tool label bound into the impact approval scope.
pub const IMPACT_APPROVAL_TOOL: &str = "impact_budget";
/// Canonical WP02 approval operation label bound into the impact approval scope.
pub const IMPACT_APPROVAL_OPERATION: &str = "impact_budget_exceeded";
/// Canonical WP02 approval risk tier for an over-budget action.
pub const IMPACT_APPROVAL_RISK: &str = "R2Modify";
/// Maximum rows returned by [`Database::list_impact_ledger`].
pub const MAX_IMPACT_LEDGER_LIST: usize = 512;

/// Wait reason persisted while an over-budget action awaits approval.
const IMPACT_WAIT_REASON: &str = "budget";
const IMPACT_LEDGER_COLUMNS: [&str; 9] = [
    "seq",
    "project_id",
    "task_id",
    "action_id",
    "impact_kind",
    "impact_value",
    "state",
    "created_at",
    "updated_at",
];
const IMPACT_ACTION_COLUMNS: [&str; 7] = [
    "project_id",
    "task_id",
    "action_id",
    "declaration_json",
    "state",
    "created_at",
    "updated_at",
];
const DISPATCHED_JOURNAL_STATES: [&str; 5] = [
    "dispatched",
    "confirmed",
    "uncertain",
    "reconciled",
    "compensated",
];

fn impact_error(label: &'static str) -> StorageError {
    StorageError::Impact(label)
}

/// Pending approval fields supplied by the security boundary so the approval
/// row, task wait and proposed ledger rows commit in one transaction. The
/// canonical scope hash is computed by `impkeeper_security::approvals`.
#[derive(Debug, Clone)]
pub struct PendingImpactApproval<'a> {
    pub tool: &'a str,
    pub operation: &'a str,
    pub target: &'a str,
    pub parameters: &'a Value,
    pub credential_scope: &'a [String],
    pub risk: &'a str,
    pub scope_hash: &'a str,
    pub one_time: bool,
}

/// Admission request for one guarded action at the runtime boundary.
#[derive(Debug, Clone)]
pub struct ImpactAdmitRequest<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub action_id: &'a str,
    pub declaration: &'a ImpactDeclaration,
    pub budget: &'a ImpactBudget,
    /// Existing approval consumed for this over-budget action, if any.
    pub approval_id: Option<&'a str>,
    /// Canonical scope hash the approval must carry for this exact action.
    pub approval_scope_hash: Option<&'a str>,
    /// Pending approval to create or reuse when no approval is supplied.
    pub pending_approval: Option<&'a PendingImpactApproval<'a>>,
    /// Optional absolute expiry for a newly created pending approval.
    pub approval_expires_at: Option<i64>,
}

/// Outcome of one impact-budget admission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ImpactAdmissionOutcome {
    Admitted {
        counts: ImpactCounts,
        prospective: ImpactCounts,
        approval_id: Option<String>,
        already_recorded: bool,
    },
    WaitingApproval {
        task: Task,
        approval_id: String,
        counts: ImpactCounts,
        prospective: ImpactCounts,
        exceeded: Vec<ImpactBound>,
    },
}

/// One durable impact ledger row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpactLedgerRow {
    pub seq: i64,
    pub project_id: String,
    pub task_id: String,
    pub action_id: String,
    pub impact_kind: String,
    pub impact_value: String,
    pub state: String,
    pub created_at: i64,
    pub updated_at: i64,
}

fn require_impact_schema(conn: &Connection) -> Result<(), StorageError> {
    if !table_exists(conn, "schema_migrations")? {
        return Err(impact_error(IMPACT_BUDGET_SCHEMA_REASON));
    }
    let version: Option<i64> =
        conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get(0)
        })?;
    if version != Some(i64::from(DB_SCHEMA_VERSION)) {
        return Err(impact_error(IMPACT_BUDGET_SCHEMA_REASON));
    }
    if !table_exists(conn, "task_impact_ledger")? {
        return Err(impact_error(IMPACT_BUDGET_SCHEMA_REASON));
    }
    for column in IMPACT_LEDGER_COLUMNS {
        if !column_exists(conn, "task_impact_ledger", column)? {
            return Err(impact_error(IMPACT_BUDGET_SCHEMA_REASON));
        }
    }
    if !table_exists(conn, "task_impact_actions")? {
        return Err(impact_error(IMPACT_BUDGET_SCHEMA_REASON));
    }
    for column in IMPACT_ACTION_COLUMNS {
        if !column_exists(conn, "task_impact_actions", column)? {
            return Err(impact_error(IMPACT_BUDGET_SCHEMA_REASON));
        }
    }
    match has_approvals_schema(conn) {
        Ok(true) => Ok(()),
        _ => Err(impact_error(IMPACT_BUDGET_SCHEMA_REASON)),
    }
}

fn ensure_declaration_unredacted(
    redactor: &dyn PayloadRedactor,
    action_id: &str,
    declaration: &ImpactDeclaration,
) -> Result<(), StorageError> {
    let original = json!({
        "action_id": action_id,
        "changed_files": &declaration.changed_files,
        "external_effect": declaration.external_effect,
        "external_effect_key": &declaration.external_effect_key,
        "targets": &declaration.targets,
    });
    if redactor.redact(&original)? != original {
        return Err(impact_error("impact_redaction"));
    }
    Ok(())
}

fn invalid_transition(task: &Task, to: &str) -> StorageError {
    StorageError::InvalidTaskTransition {
        task_id: task.task_id.clone(),
        from: task.status.as_str().to_string(),
        to: to.to_string(),
    }
}

fn require_task_lease_proof(
    conn: &Connection,
    task_id: &str,
    proof: LeaseProof<'_>,
    now: i64,
) -> Result<(), StorageError> {
    let lease = load_lease_tx(conn, task_id)?.ok_or_else(|| StorageError::LeaseNotFound {
        task_id: task_id.to_string(),
    })?;
    if lease.owner != proof.owner || lease.lease_epoch != proof.lease_epoch {
        return Err(StorageError::StaleLease {
            task_id: task_id.to_string(),
        });
    }
    if now >= lease.expires_at {
        return Err(StorageError::LeaseExpired {
            task_id: task_id.to_string(),
        });
    }
    Ok(())
}

fn valid_scope_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn counts_json(counts: &ImpactCounts) -> Value {
    json!({
        "changed_files": counts.changed_files,
        "external_effects": counts.external_effects,
        "distinct_targets": counts.distinct_targets,
    })
}

fn budget_json(budget: &ImpactBudget) -> Value {
    json!({
        "max_changed_files": budget.max_changed_files,
        "max_external_effects": budget.max_external_effects,
        "max_distinct_targets": budget.max_distinct_targets,
    })
}

fn exceeded_labels(exceeded: &[ImpactBound]) -> Vec<&'static str> {
    ImpactBound::ALL
        .into_iter()
        .filter(|bound| exceeded.contains(bound))
        .map(|bound| bound.label())
        .collect()
}

/// Canonical scope parameters the approval is bound to: exact action id,
/// canonical declaration, budget and the exceeded bound labels.
fn canonical_parameters(
    action_id: &str,
    declaration: &ImpactDeclaration,
    budget: &ImpactBudget,
    exceeded: &[ImpactBound],
) -> Value {
    let canonical = declaration.canonical();
    json!({
        "action_id": action_id,
        "declaration": {
            "changed_files": canonical.changed_files,
            "external_effect": canonical.external_effect,
            "external_effect_key": canonical.external_effect_key,
            "targets": canonical.targets,
        },
        "budget": budget_json(budget),
        "exceeded": exceeded_labels(exceeded),
    })
}

/// Field-for-field mirror of the WP02 `ApprovalScope` serialization used for
/// its canonical scope hash. Storage recomputes the hash from the exact
/// boundary fields so a caller-supplied hash can never diverge from them.
#[derive(Serialize)]
struct CanonicalApprovalScope<'a> {
    project_id: &'a str,
    task_id: &'a str,
    tool: &'a str,
    operation: &'a str,
    target: &'a str,
    parameters: &'a Value,
    credential_scope: &'a [String],
    risk: &'a str,
}

#[allow(clippy::too_many_arguments)]
fn canonical_scope_hash(
    project_id: &str,
    task_id: &str,
    tool: &str,
    operation: &str,
    target: &str,
    parameters: &Value,
    credential_scope: &[String],
    risk: &str,
) -> String {
    let scope = CanonicalApprovalScope {
        project_id,
        task_id,
        tool,
        operation,
        target,
        parameters,
        credential_scope,
        risk,
    };
    let canonical = serde_json::to_vec(&scope).expect("impact approval scope serializes");
    hex::encode(Sha256::digest(&canonical))
}

fn parameters_match(
    parameters: &Value,
    action_id: &str,
    declaration: &ImpactDeclaration,
    budget: &ImpactBudget,
    exceeded: &[ImpactBound],
) -> bool {
    let Some(object) = parameters.as_object() else {
        return false;
    };
    let expected_keys: BTreeSet<&str> = ["action_id", "declaration", "budget", "exceeded"]
        .into_iter()
        .collect();
    if object.keys().map(String::as_str).collect::<BTreeSet<_>>() != expected_keys {
        return false;
    }
    let canonical = declaration.canonical();
    let Some(declaration_object) = parameters.get("declaration").and_then(Value::as_object) else {
        return false;
    };
    let expected_declaration_keys: BTreeSet<&str> = [
        "changed_files",
        "external_effect",
        "external_effect_key",
        "targets",
    ]
    .into_iter()
    .collect();
    if declaration_object
        .keys()
        .map(String::as_str)
        .collect::<BTreeSet<_>>()
        != expected_declaration_keys
    {
        return false;
    }
    let stored_files: Option<Vec<String>> = parameters
        .get("declaration")
        .and_then(|value| value.get("changed_files"))
        .and_then(|value| serde_json::from_value(value.clone()).ok());
    let stored_targets: Option<Vec<String>> = parameters
        .get("declaration")
        .and_then(|value| value.get("targets"))
        .and_then(|value| serde_json::from_value(value.clone()).ok());
    if stored_files.as_deref() != Some(canonical.changed_files.as_slice())
        || stored_targets.as_deref() != Some(canonical.targets.as_slice())
        || parameters
            .get("declaration")
            .and_then(|value| value.get("external_effect"))
            .and_then(Value::as_bool)
            != Some(canonical.external_effect)
    {
        return false;
    }
    let stored_key: Option<Option<String>> = match parameters
        .get("declaration")
        .and_then(|value| value.get("external_effect_key"))
    {
        Some(Value::Null) => Some(None),
        Some(Value::String(key)) => Some(Some(key.clone())),
        _ => None,
    };
    if stored_key.as_ref() != Some(&canonical.external_effect_key) {
        return false;
    }
    let stored_budget = parameters.get("budget");
    let budget_matches = stored_budget
        .and_then(|value| serde_json::from_value::<ImpactBudget>(value.clone()).ok())
        .is_some_and(|stored| {
            stored.max_changed_files == budget.max_changed_files
                && stored.max_external_effects == budget.max_external_effects
                && stored.max_distinct_targets == budget.max_distinct_targets
        });
    if !budget_matches {
        return false;
    }
    if parameters.get("action_id").and_then(Value::as_str) != Some(action_id) {
        return false;
    }
    let Some(stored_exceeded) = parameters.get("exceeded").and_then(Value::as_array) else {
        return false;
    };
    let mut stored_labels: BTreeSet<&str> = BTreeSet::new();
    for value in stored_exceeded {
        let Some(label) = value.as_str() else {
            return false;
        };
        if !ImpactBound::ALL.iter().any(|bound| bound.label() == label) {
            return false;
        }
        stored_labels.insert(label);
    }
    exceeded
        .iter()
        .all(|bound| stored_labels.contains(bound.label()))
}

struct ActionMarker {
    state: String,
    declaration: ImpactDeclaration,
}

struct ConfirmedImpact {
    files: BTreeSet<String>,
    targets: BTreeSet<String>,
    external_effects: BTreeSet<String>,
}

fn load_confirmed(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<ConfirmedImpact, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT action_id, impact_kind, impact_value
         FROM task_impact_ledger
         WHERE project_id = ?1 AND task_id = ?2 AND state = 'committed'
         ORDER BY impact_kind ASC, impact_value ASC, action_id ASC",
    )?;
    let rows = stmt.query_map(params![project_id, task_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut files = BTreeSet::new();
    let mut targets = BTreeSet::new();
    let mut external_effects = BTreeSet::new();
    for row in rows {
        let (row_action, kind, value) = row?;
        if !is_valid_action_id(&row_action) {
            return Err(StorageError::InvalidStoredValue("impact_action_id".into()));
        }
        match kind.as_str() {
            "changed_file" => {
                if !is_valid_impact_value(&value, ImpactValueKind::ChangedFile) {
                    return Err(StorageError::InvalidStoredValue("impact_value".into()));
                }
                files.insert(value.clone());
            }
            "target" => {
                if !is_valid_impact_value(&value, ImpactValueKind::Target) {
                    return Err(StorageError::InvalidStoredValue("impact_value".into()));
                }
                targets.insert(value.clone());
            }
            "external_effect" => {
                if !is_valid_impact_value(&value, ImpactValueKind::Target) {
                    return Err(StorageError::InvalidStoredValue("impact_value".into()));
                }
                external_effects.insert(value.clone());
            }
            _ => {
                return Err(StorageError::InvalidStoredValue("impact_kind".into()));
            }
        }
    }
    // Confirmed external effects are the disjoint identity union of the task's
    // dispatched-state journal rows (idempotency key) and the committed ledger
    // external_effect identities (declared external-effect key, defaulting to
    // the action id). The same effect in both sources counts once.
    let journal_states = DISPATCHED_JOURNAL_STATES
        .iter()
        .map(|state| format!("'{state}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let query = format!(
        "SELECT idem_key FROM journal
         WHERE project_id = ?1 AND task_id = ?2 AND state IN ({journal_states})"
    );
    let mut journal = conn.prepare(&query)?;
    let journal_keys =
        journal.query_map(params![project_id, task_id], |row| row.get::<_, String>(0))?;
    for key in journal_keys {
        let key = key?;
        if key.is_empty() {
            return Err(StorageError::InvalidStoredValue("impact_value".into()));
        }
        external_effects.insert(key);
    }
    Ok(ConfirmedImpact {
        files,
        targets,
        external_effects,
    })
}

fn load_action_marker(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
    action_id: &str,
) -> Result<Option<ActionMarker>, StorageError> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT state, declaration_json FROM task_impact_actions
             WHERE project_id = ?1 AND task_id = ?2 AND action_id = ?3",
            params![project_id, task_id, action_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((state, encoded)) = row else {
        return Ok(None);
    };
    if state != "proposed" && state != "committed" {
        return Err(StorageError::InvalidStoredValue(
            "impact_action_state".into(),
        ));
    }
    let declaration: ImpactDeclaration = serde_json::from_str(&encoded)
        .map_err(|_| StorageError::InvalidStoredValue("impact_action_declaration".into()))?;
    declaration
        .validate()
        .map_err(|_| StorageError::InvalidStoredValue("impact_action_declaration".into()))?;
    if declaration.canonical() != declaration {
        return Err(StorageError::InvalidStoredValue(
            "impact_action_declaration".into(),
        ));
    }
    Ok(Some(ActionMarker { state, declaration }))
}

fn write_action_marker_tx(
    tx: &Transaction<'_>,
    project_id: &str,
    task_id: &str,
    action_id: &str,
    declaration: &ImpactDeclaration,
    state: &str,
    now: i64,
) -> Result<(), StorageError> {
    let canonical = declaration.canonical();
    let encoded =
        serde_json::to_string(&canonical).map_err(|_| impact_error("impact_action_declaration"))?;
    if state == "committed" {
        tx.execute(
            "INSERT INTO task_impact_actions
                (project_id, task_id, action_id, declaration_json, state,
                 created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'committed', ?5, ?5)
             ON CONFLICT (project_id, task_id, action_id)
             DO UPDATE SET declaration_json = excluded.declaration_json,
                           state = 'committed',
                           updated_at = excluded.updated_at",
            params![project_id, task_id, action_id, encoded, now],
        )?;
    } else {
        tx.execute(
            "INSERT INTO task_impact_actions
                (project_id, task_id, action_id, declaration_json, state,
                 created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'proposed', ?5, ?5)
             ON CONFLICT (project_id, task_id, action_id)
             DO UPDATE SET updated_at = excluded.updated_at",
            params![project_id, task_id, action_id, encoded, now],
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn upsert_ledger_row_tx(
    tx: &Transaction<'_>,
    project_id: &str,
    task_id: &str,
    action_id: &str,
    kind: &str,
    value: &str,
    state: &str,
    now: i64,
) -> Result<(), StorageError> {
    if state == "committed" {
        tx.execute(
            "INSERT INTO task_impact_ledger
                (project_id, task_id, action_id, impact_kind, impact_value, state,
                 created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'committed', ?6, ?6)
             ON CONFLICT (project_id, task_id, action_id, impact_kind, impact_value)
             DO UPDATE SET state = 'committed', updated_at = excluded.updated_at",
            params![project_id, task_id, action_id, kind, value, now],
        )?;
    } else {
        tx.execute(
            "INSERT INTO task_impact_ledger
                (project_id, task_id, action_id, impact_kind, impact_value, state,
                 created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'proposed', ?6, ?6)
             ON CONFLICT (project_id, task_id, action_id, impact_kind, impact_value)
             DO NOTHING",
            params![project_id, task_id, action_id, kind, value, now],
        )?;
    }
    Ok(())
}

fn write_ledger_rows_tx(
    tx: &Transaction<'_>,
    project_id: &str,
    task_id: &str,
    action_id: &str,
    declaration: &ImpactDeclaration,
    state: &str,
    now: i64,
) -> Result<(), StorageError> {
    let canonical = declaration.canonical();
    for file in &canonical.changed_files {
        upsert_ledger_row_tx(
            tx,
            project_id,
            task_id,
            action_id,
            "changed_file",
            file,
            state,
            now,
        )?;
    }
    for target in &canonical.targets {
        upsert_ledger_row_tx(
            tx, project_id, task_id, action_id, "target", target, state, now,
        )?;
    }
    if canonical.external_effect {
        let identity = canonical
            .external_effect_key
            .as_deref()
            .unwrap_or(action_id);
        upsert_ledger_row_tx(
            tx,
            project_id,
            task_id,
            action_id,
            "external_effect",
            identity,
            state,
            now,
        )?;
    }
    Ok(())
}

fn append_impact_event(
    tx: &Transaction<'_>,
    project_id: &str,
    task_id: &str,
    state_version: u32,
    payload: Value,
    now: i64,
    redactor: &dyn PayloadRedactor,
) -> Result<(), StorageError> {
    insert_event_tx(
        tx,
        project_id,
        task_id,
        EventType::ImpactBudgetChanged,
        payload,
        state_version,
        now,
        redactor,
    )?;
    Ok(())
}

fn canonical_public(
    action_id: &str,
    declaration: &ImpactDeclaration,
    budget: &ImpactBudget,
) -> Value {
    let canonical = declaration.canonical();
    json!({
        "action_id": action_id,
        "declaration": {
            "changed_files": canonical.changed_files,
            "external_effect": canonical.external_effect,
            "external_effect_key": canonical.external_effect_key,
            "targets": canonical.targets,
        },
        "budget": budget_json(budget),
    })
}

impl Database {
    /// Read-only prospective evaluation of one action against the task's
    /// durable counts. Never writes, never consumes an approval.
    pub fn evaluate_impact_budget(
        &self,
        project_id: &str,
        task_id: &str,
        action_id: &str,
        declaration: &ImpactDeclaration,
        budget: &ImpactBudget,
    ) -> Result<ImpactEvaluation, StorageError> {
        require_impact_schema(&self.conn)?;
        validate_token("project_id", project_id)?;
        validate_token("task_id", task_id)?;
        if !is_valid_action_id(action_id) {
            return Err(impact_error("impact_action_id"));
        }
        budget
            .validate()
            .map_err(|error| impact_error(error.label()))?;
        declaration
            .validate()
            .map_err(|error| impact_error(error.label()))?;
        let confirmed = load_confirmed(&self.conn, project_id, task_id)?;
        let marker = load_action_marker(&self.conn, project_id, task_id, action_id)?;
        let files: Vec<String> = confirmed.files.iter().cloned().collect();
        let targets: Vec<String> = confirmed.targets.iter().cloned().collect();
        let recorded = marker.as_ref().is_some_and(|marker| {
            marker.state == "committed" && marker.declaration == declaration.canonical()
        });
        if recorded {
            let counts = ImpactCounts {
                changed_files: u32::try_from(files.len()).unwrap_or(u32::MAX),
                external_effects: u32::try_from(confirmed.external_effects.len())
                    .unwrap_or(u32::MAX),
                distinct_targets: u32::try_from(targets.len()).unwrap_or(u32::MAX),
            };
            let exceeded = impact_exceeded(budget, &counts);
            return Ok(ImpactEvaluation {
                budget: *budget,
                confirmed: counts,
                prospective: counts,
                exceeded,
            });
        }
        let external_effects: Vec<String> = confirmed.external_effects.iter().cloned().collect();
        evaluate_impact_sets(budget, declaration, &files, &external_effects, &targets)
            .map_err(|error| impact_error(error.label()))
    }

    /// Reads the retained impact ledger rows of one task in insertion order,
    /// bounded to the most recent [`MAX_IMPACT_LEDGER_LIST`] rows.
    pub fn list_impact_ledger(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<ImpactLedgerRow>, StorageError> {
        require_impact_schema(&self.conn)?;
        validate_token("project_id", project_id)?;
        validate_token("task_id", task_id)?;
        let limit = i64::try_from(MAX_IMPACT_LEDGER_LIST).unwrap_or(i64::MAX);
        let query = "SELECT seq, project_id, task_id, action_id, impact_kind, impact_value,
                            state, created_at, updated_at
                     FROM (
                         SELECT seq, project_id, task_id, action_id, impact_kind, impact_value,
                                state, created_at, updated_at
                         FROM task_impact_ledger
                         WHERE project_id = ?1 AND task_id = ?2
                         ORDER BY seq DESC LIMIT ?3
                     )
                     ORDER BY seq ASC";
        let mut stmt = self.conn.prepare(query)?;
        let rows = stmt.query_map(params![project_id, task_id, limit], |row| {
            Ok(ImpactLedgerRow {
                seq: row.get(0)?,
                project_id: row.get(1)?,
                task_id: row.get(2)?,
                action_id: row.get(3)?,
                impact_kind: row.get(4)?,
                impact_value: row.get(5)?,
                state: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
            })
        })?;
        let mut ledger = Vec::new();
        for row in rows {
            ledger.push(row?);
        }
        Ok(ledger)
    }

    /// Admits one guarded action at the runtime boundary before dispatch.
    ///
    /// Within budget the committed ledger rows are written and the caller
    /// proceeds exactly as before. Over budget without an approval the task is
    /// parked in `waiting` with `wait_reason = budget` and
    /// `resume_policy = manual`, its task lease is released, one pending WP02
    /// approval bound to the exact action is created (or the existing pending
    /// approval for the same scope is reused) and the task lease/status,
    /// ledger and events commit in one IMMEDIATE transaction. With an approved
    /// one-time approval the approval is consumed by compare-and-set in the
    /// same transaction as the committed ledger rows and the
    /// `approved_dispatch` event; no other status or refusal writes anything.
    pub fn admit_impact_action(
        &mut self,
        request: &ImpactAdmitRequest<'_>,
        proof: LeaseProof<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ImpactAdmissionOutcome, StorageError> {
        require_impact_schema(&self.conn)?;
        validate_token("project_id", request.project_id)?;
        validate_token("task_id", request.task_id)?;
        validate_owner(proof.owner)?;
        if !is_valid_action_id(request.action_id) {
            return Err(impact_error("impact_action_id"));
        }
        request
            .budget
            .validate()
            .map_err(|error| impact_error(error.label()))?;
        request
            .declaration
            .validate()
            .map_err(|error| impact_error(error.label()))?;
        let canonical = request.declaration.canonical();
        ensure_declaration_unredacted(redactor, request.action_id, &canonical)?;
        let now = clock.now_unix_seconds();
        if let Some(approval_id) = request.approval_id {
            if validate_token("approval_id", approval_id).is_err() || approval_id.len() > 64 {
                return Err(impact_error("impact_approval_missing"));
            }
            if !request.approval_scope_hash.is_some_and(valid_scope_hash) {
                return Err(impact_error("impact_approval_scope_mismatch"));
            }
        } else if let Some(expires_at) = request.approval_expires_at
            && expires_at <= now
        {
            return Err(impact_error("impact_approval_expiry"));
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        // ADR 0160: approvals created at or before this timestamp are dead.
        let watermark = crate::emergency_stop::authority_watermark_conn(&tx)?;
        let task = load_task(&tx, request.project_id, request.task_id)?;
        crate::emergency_stop::require_task_emergency_clear(
            &tx,
            request.project_id,
            request.task_id,
        )?;
        if crate::conflicts::open_conflict_exists(&tx, request.project_id, request.task_id)? {
            return Err(StorageError::ConflictReviewBlocked {
                task_id: request.task_id.to_string(),
            });
        }
        if !task.status.requires_lease() {
            return Err(invalid_transition(&task, "impact_admission"));
        }
        require_task_lease_proof(&tx, request.task_id, proof, now)?;

        let confirmed = load_confirmed(&tx, request.project_id, request.task_id)?;
        let marker =
            load_action_marker(&tx, request.project_id, request.task_id, request.action_id)?;
        let files: Vec<String> = confirmed.files.iter().cloned().collect();
        let targets: Vec<String> = confirmed.targets.iter().cloned().collect();
        let external_effects: Vec<String> = confirmed.external_effects.iter().cloned().collect();
        let confirmed_counts = ImpactCounts {
            changed_files: u32::try_from(files.len()).unwrap_or(u32::MAX),
            external_effects: u32::try_from(external_effects.len()).unwrap_or(u32::MAX),
            distinct_targets: u32::try_from(targets.len()).unwrap_or(u32::MAX),
        };

        if let Some(marker) = &marker {
            if marker.declaration != canonical {
                return Err(impact_error("impact_action_conflict"));
            }
            if marker.state == "committed" {
                return Ok(ImpactAdmissionOutcome::Admitted {
                    counts: confirmed_counts,
                    prospective: confirmed_counts,
                    approval_id: None,
                    already_recorded: true,
                });
            }
        }

        let evaluation = evaluate_impact_sets(
            request.budget,
            &canonical,
            &files,
            &external_effects,
            &targets,
        )
        .map_err(|error| impact_error(error.label()))?;
        let parameters = canonical_parameters(
            request.action_id,
            &canonical,
            request.budget,
            &evaluation.exceeded,
        );
        let expected_canonical_hash = canonical_scope_hash(
            request.project_id,
            request.task_id,
            IMPACT_APPROVAL_TOOL,
            IMPACT_APPROVAL_OPERATION,
            request.action_id,
            &parameters,
            &[],
            IMPACT_APPROVAL_RISK,
        );

        if evaluation.within_budget() {
            if request.approval_id.is_some() {
                return Err(impact_error("impact_approval_unexpected"));
            }
            write_ledger_rows_tx(
                &tx,
                request.project_id,
                request.task_id,
                request.action_id,
                &canonical,
                "committed",
                now,
            )?;
            write_action_marker_tx(
                &tx,
                request.project_id,
                request.task_id,
                request.action_id,
                &canonical,
                "committed",
                now,
            )?;
            tx.commit()?;
            return Ok(ImpactAdmissionOutcome::Admitted {
                counts: confirmed_counts,
                prospective: evaluation.prospective,
                approval_id: None,
                already_recorded: false,
            });
        }

        if let Some(approval_id) = request.approval_id {
            let expected_hash = request
                .approval_scope_hash
                .ok_or_else(|| impact_error("impact_approval_scope_mismatch"))?;
            if expected_hash != expected_canonical_hash {
                return Err(impact_error("impact_approval_scope_mismatch"));
            }
            let Some(record) = get_approval_record_tx(&tx, approval_id)? else {
                return Err(impact_error("impact_approval_missing"));
            };
            if record.project_id != request.project_id
                || record.task_id != request.task_id
                || record.tool != IMPACT_APPROVAL_TOOL
                || record.operation != IMPACT_APPROVAL_OPERATION
                || record.target != request.action_id
                || record.scope_hash != expected_hash
                || !record.one_time
                || !record.credential_scope.is_empty()
                || record.risk != IMPACT_APPROVAL_RISK
                || canonical_scope_hash(
                    &record.project_id,
                    &record.task_id,
                    &record.tool,
                    &record.operation,
                    &record.target,
                    &record.parameters,
                    &record.credential_scope,
                    &record.risk,
                ) != record.scope_hash
                || !parameters_match(
                    &record.parameters,
                    request.action_id,
                    &canonical,
                    request.budget,
                    &evaluation.exceeded,
                )
            {
                return Err(impact_error("impact_approval_scope_mismatch"));
            }
            // Expiry keeps its precedence over the emergency-stop watermark
            // (matching `ApprovalStore::approve`/`revalidate` and
            // `ExtensionAuthority::verify_extension_approval`): an expired
            // pre-stop approved impact approval reports
            // `impact_approval_expired`, not `impact_approval_invalidated`.
            if matches!(record.status, ApprovalRecordStatus::Approved { .. })
                && record
                    .expires_at
                    .is_some_and(|expires_at| now >= expires_at)
            {
                let mut expired = record.clone();
                expired.status = ApprovalRecordStatus::Expired { at: now };
                update_approval_record_tx(&tx, &record.status, &expired, redactor)?;
                tx.commit()?;
                return Err(impact_error("impact_approval_expired"));
            }
            if matches!(
                record.status,
                ApprovalRecordStatus::Pending | ApprovalRecordStatus::Approved { .. }
            ) && watermark.is_some_and(|watermark| record.created_at <= watermark)
            {
                return Err(impact_error("impact_approval_invalidated"));
            }
            match &record.status {
                ApprovalRecordStatus::Pending => {
                    return Err(impact_error("impact_approval_pending"));
                }
                ApprovalRecordStatus::Denied { .. } => {
                    return Err(impact_error("impact_approval_denied"));
                }
                ApprovalRecordStatus::Invalidated { .. } => {
                    return Err(impact_error("impact_approval_invalidated"));
                }
                ApprovalRecordStatus::Consumed { .. } => {
                    return Err(impact_error("impact_approval_consumed"));
                }
                ApprovalRecordStatus::Expired { .. } => {
                    return Err(impact_error("impact_approval_expired"));
                }
                ApprovalRecordStatus::Approved { .. } => {
                    let mut consumed = record.clone();
                    consumed.status = ApprovalRecordStatus::Consumed { at: now };
                    if let Err(error) =
                        update_approval_record_tx(&tx, &record.status, &consumed, redactor)
                    {
                        return match error {
                            StorageError::Approval(APPROVALS_CONFLICT_LABEL) => {
                                Err(impact_error("impact_approval_consumed"))
                            }
                            other => Err(other),
                        };
                    }
                    write_ledger_rows_tx(
                        &tx,
                        request.project_id,
                        request.task_id,
                        request.action_id,
                        &canonical,
                        "committed",
                        now,
                    )?;
                    write_action_marker_tx(
                        &tx,
                        request.project_id,
                        request.task_id,
                        request.action_id,
                        &canonical,
                        "committed",
                        now,
                    )?;
                    append_impact_event(
                        &tx,
                        request.project_id,
                        request.task_id,
                        task.version,
                        json!({
                            "action": "approved_dispatch",
                            "action_id": request.action_id,
                            "approval_id": approval_id,
                            "exceeded": exceeded_labels(&evaluation.exceeded),
                            "counts": counts_json(&confirmed_counts),
                            "prospective": counts_json(&evaluation.prospective),
                            "budget": budget_json(request.budget),
                        }),
                        now,
                        redactor,
                    )?;
                    tx.commit()?;
                    return Ok(ImpactAdmissionOutcome::Admitted {
                        counts: confirmed_counts,
                        prospective: evaluation.prospective,
                        approval_id: Some(approval_id.to_string()),
                        already_recorded: false,
                    });
                }
            }
        }

        let pending = request
            .pending_approval
            .ok_or_else(|| impact_error("impact_approval_missing"))?;
        if pending.tool != IMPACT_APPROVAL_TOOL
            || pending.operation != IMPACT_APPROVAL_OPERATION
            || pending.risk != IMPACT_APPROVAL_RISK
            || pending.target != request.action_id
            || !pending.one_time
            || !pending.credential_scope.is_empty()
            || pending.scope_hash != expected_canonical_hash
            || !parameters_match(
                pending.parameters,
                request.action_id,
                &canonical,
                request.budget,
                &evaluation.exceeded,
            )
        {
            return Err(impact_error("impact_approval_scope_mismatch"));
        }
        let existing: Option<String> = tx
            .query_row(
                "SELECT id FROM approvals
                 WHERE scope_hash = ?1 AND status = 'pending' AND tool = ?2
                   AND operation = ?3 AND project_id = ?4 AND task_id = ?5
                   AND target = ?6 AND (?7 IS NULL OR created_at > ?7)
                 ORDER BY seq DESC LIMIT 1",
                params![
                    pending.scope_hash,
                    IMPACT_APPROVAL_TOOL,
                    IMPACT_APPROVAL_OPERATION,
                    request.project_id,
                    request.task_id,
                    request.action_id,
                    watermark
                ],
                |row| row.get(0),
            )
            .optional()?;
        let approval_id = match existing {
            Some(id) => {
                // Reuse only a pending approval whose stored row still matches
                // every canonical field, parameter, risk, one-time flag and
                // recomputed scope hash of this exact action.
                let Some(record) = get_approval_record_tx(&tx, &id)? else {
                    return Err(impact_error("impact_approval_scope_mismatch"));
                };
                if record.project_id != request.project_id
                    || record.task_id != request.task_id
                    || record.tool != IMPACT_APPROVAL_TOOL
                    || record.operation != IMPACT_APPROVAL_OPERATION
                    || record.target != request.action_id
                    || !record.one_time
                    || !record.credential_scope.is_empty()
                    || record.risk != IMPACT_APPROVAL_RISK
                    || record.scope_hash != expected_canonical_hash
                    || canonical_scope_hash(
                        &record.project_id,
                        &record.task_id,
                        &record.tool,
                        &record.operation,
                        &record.target,
                        &record.parameters,
                        &record.credential_scope,
                        &record.risk,
                    ) != record.scope_hash
                    || !parameters_match(
                        &record.parameters,
                        request.action_id,
                        &canonical,
                        request.budget,
                        &evaluation.exceeded,
                    )
                {
                    return Err(impact_error("impact_approval_scope_mismatch"));
                }
                id
            }
            None => {
                // ADR 0160 same-second boundary: a pending impact approval
                // inserted in the activation second (`now <= watermark`) would
                // be dead on arrival (its `created_at` is stale against the
                // watermark), so the request is refused with the fixed impact
                // refusal label before any pending row or waiting transition
                // is written.
                if watermark.is_some_and(|watermark| now <= watermark) {
                    return Err(impact_error("impact_approval_invalidated"));
                }
                let record = ApprovalRecord {
                    id: "pending".to_string(),
                    project_id: request.project_id.to_string(),
                    task_id: request.task_id.to_string(),
                    tool: IMPACT_APPROVAL_TOOL.to_string(),
                    operation: IMPACT_APPROVAL_OPERATION.to_string(),
                    target: request.action_id.to_string(),
                    parameters: pending.parameters.clone(),
                    credential_scope: Vec::new(),
                    risk: IMPACT_APPROVAL_RISK.to_string(),
                    scope_hash: pending.scope_hash.to_string(),
                    status: ApprovalRecordStatus::Pending,
                    one_time: true,
                    created_at: now,
                    expires_at: request.approval_expires_at,
                };
                insert_pending_approval_tx(&tx, &record, redactor)?
            }
        };
        write_ledger_rows_tx(
            &tx,
            request.project_id,
            request.task_id,
            request.action_id,
            &canonical,
            "proposed",
            now,
        )?;
        write_action_marker_tx(
            &tx,
            request.project_id,
            request.task_id,
            request.action_id,
            &canonical,
            "proposed",
            now,
        )?;
        let new_version = task.version + 1;
        tx.execute(
            "UPDATE tasks
             SET status = 'waiting', wait_reason = ?1, resume_policy = ?2,
                 next_eligible_at = NULL, version = ?3, updated_at = ?4
             WHERE task_id = ?5",
            params![
                IMPACT_WAIT_REASON,
                ResumePolicy::Manual.as_str(),
                i64::from(new_version),
                now,
                request.task_id
            ],
        )?;
        tx.execute(
            "DELETE FROM task_leases WHERE task_id = ?1",
            params![request.task_id],
        )?;
        insert_event_tx(
            &tx,
            request.project_id,
            request.task_id,
            EventType::TaskStatusChanged,
            json!({
                "from": task.status.as_str(),
                "to": "waiting",
                "reason": IMPACT_WAIT_REASON,
                "resume_policy": ResumePolicy::Manual.as_str(),
                "approval_id": approval_id,
                "action_id": request.action_id,
                "exceeded": exceeded_labels(&evaluation.exceeded),
            }),
            new_version,
            now,
            redactor,
        )?;
        append_impact_event(
            &tx,
            request.project_id,
            request.task_id,
            new_version,
            json!({
                "action": "approval_required",
                "action_id": request.action_id,
                "approval_id": approval_id,
                "exceeded": exceeded_labels(&evaluation.exceeded),
                "counts": counts_json(&confirmed_counts),
                "prospective": counts_json(&evaluation.prospective),
                "budget": budget_json(request.budget),
            }),
            now,
            redactor,
        )?;
        crate::eta::recompute_eta_tx(&tx, request.project_id, request.task_id, redactor, now)?;
        tx.commit()?;
        Ok(ImpactAdmissionOutcome::WaitingApproval {
            task: Task {
                status: TaskStatus::Waiting,
                wait_reason: Some(IMPACT_WAIT_REASON.to_string()),
                resume_policy: ResumePolicy::Manual,
                next_eligible_at: None,
                version: new_version,
                updated_at: now,
                ..task
            },
            approval_id,
            counts: confirmed_counts,
            prospective: evaluation.prospective,
            exceeded: evaluation.exceeded,
        })
    }

    /// Latest impact approval of exactly this canonical scope, if the owner has
    /// approved or denied it after any emergency stop. Read-only; admission
    /// revalidates the whole record.
    pub fn decided_impact_approval(
        &self,
        scope_hash: &str,
    ) -> Result<Option<String>, StorageError> {
        let watermark = crate::emergency_stop::authority_watermark_conn(&self.conn)?;
        let latest: Option<(String, String, i64)> = self
            .conn
            .query_row(
                "SELECT id, status, created_at FROM approvals
                 WHERE scope_hash = ?1 AND tool = ?2 ORDER BY seq DESC LIMIT 1",
                params![scope_hash, IMPACT_APPROVAL_TOOL],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        Ok(latest
            .filter(|(_, status, created_at)| {
                matches!(status.as_str(), "approved" | "denied")
                    && watermark.is_none_or(|watermark| *created_at > watermark)
            })
            .map(|(id, _, _)| id))
    }

    /// Canonical scope parameters for one over-budget action; exposed so the
    /// orchestrator security boundary hashes exactly the stored fields.
    pub fn impact_scope_parameters(
        action_id: &str,
        declaration: &ImpactDeclaration,
        budget: &ImpactBudget,
        exceeded: &[ImpactBound],
    ) -> Value {
        canonical_parameters(action_id, declaration, budget, exceeded)
    }

    /// Canonical public action description used by read surfaces and tests.
    pub fn impact_action_description(
        action_id: &str,
        declaration: &ImpactDeclaration,
        budget: &ImpactBudget,
    ) -> Value {
        canonical_public(action_id, declaration, budget)
    }
}
