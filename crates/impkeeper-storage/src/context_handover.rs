//! WP07 slice 2: provider-neutral continuation and handover integration.
//!
//! The canonical context snapshot is built deterministically from
//! authoritative runtime records plus bounded host authority and model
//! semantic entries; a context rotation and the session handover transition
//! are committed in one immediate transaction for `session_rotation`,
//! `provider_change` and `failover`; and a read-only continuation returns the
//! stored canonical snapshot after an authorized provider/model switch without
//! consulting provider caches, session IDs or reasoning handles.
//!
//! Every API is an explicit trusted-host call, is schema-gated (handover
//! schema 13 plus context schema 18, both failing closed) and never calls a
//! provider, model, worker or network.

use impkeeper_context::{RotationReason, RotationResource};
use impkeeper_core::clock::Clock;
use impkeeper_core::event::EventType;
use impkeeper_core::redaction::PayloadRedactor;
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::context_engine::{
    ContextRotation, identity_redaction_unchecked, require_context_engine_schema,
    validate_context_identity,
};
use crate::db::{Database, insert_event_row_tx, load_task};
use crate::error::StorageError;
use crate::handover::{
    ContextEntry, ContextEntryDraft, HandoverDraft, HandoverEnvelope, HandoverKind,
    HandoverOutcome, MAX_CONTEXT_ENTRIES, MAX_CONTEXT_ENTRY_CHARS, MAX_CONTEXT_ENTRY_KIND_CHARS,
    MAX_HANDOVER_NOTE_CHARS, MAX_HANDOVER_ROUTE_CHARS, MAX_LOSS_NOTE_CHARS, MAX_LOSS_NOTES,
    TaskContextSnapshot, TaskHandover, checkpoint_exists, is_token, latest_handover_conn,
    load_context_snapshot_conn, protected_context_floor, redact_text, redact_unchanged,
    require_handover_schema, require_handover_task_state, validate_handover_envelope,
    validate_text, write_handover_tx,
};
use crate::orchestrator::{AttemptMode, TaskAttempt, load_attempt_tx};

/// Fixed host-supplied authoritative entry kinds. The builder itself owns
/// `task_status`, `checkpoint`, `uncertain_effect` and `loop_stop`; models may
/// only add entries whose kind starts with `SEMANTIC_KIND_PREFIX`.
pub const HOST_AUTHORITY_KINDS: [&str; 5] = [
    "objective",
    "acceptance_criterion",
    "project_rule",
    "confirmed_decision",
    "pending_approval",
];
pub const SEMANTIC_KIND_PREFIX: &str = "semantic.";

#[derive(Debug, Clone, Copy)]
pub struct ContextHandoverDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_task_version: u32,
    pub kind: &'a str,
    pub source_provider: &'a str,
    pub source_model: &'a str,
    pub target_provider: &'a str,
    pub target_model: &'a str,
    pub source_session: &'a str,
    pub target_session: &'a str,
    pub checkpoint_version: u32,
    pub target_context_tokens: Option<u64>,
    pub actor: &'a str,
    pub note: &'a str,
    pub rotation_reason: RotationReason,
    pub resource: RotationResource,
    pub authority_entries: &'a [ContextEntryDraft<'a>],
    pub semantic_entries: &'a [ContextEntryDraft<'a>],
    pub loss_notes: &'a [&'a str],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContextHandoverOutcome {
    pub snapshot: TaskContextSnapshot,
    pub rotation: ContextRotation,
    pub handover: TaskHandover,
    pub task: crate::db::Task,
    pub attempt: TaskAttempt,
    pub protected_context_floor: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextContinuation {
    pub project_id: String,
    pub task_id: String,
    pub handover_seq: u32,
    pub kind: HandoverKind,
    pub target_provider: String,
    pub target_model: String,
    pub checkpoint_version: u32,
    pub context_version: u32,
    pub protected_context_floor: u64,
    pub entries: Vec<ContextEntry>,
    pub loss_notes: Vec<String>,
}

/// Rotation reasons compatible with each handover kind: a repository/view
/// rotation (`session_rotation`) carries a manual or shift-in-work reason, a
/// provider switch (`provider_change`) carries a provider-change or
/// unsuitable-model reason, and a failover carries a provider-change reason.
pub fn rotation_reason_allowed(kind: HandoverKind, reason: RotationReason) -> bool {
    match kind {
        HandoverKind::SessionRotation => {
            matches!(reason, RotationReason::Manual | RotationReason::ShiftInWork)
        }
        HandoverKind::ProviderChange => {
            matches!(
                reason,
                RotationReason::ProviderChange | RotationReason::UnsuitableModel
            )
        }
        HandoverKind::Failover => matches!(reason, RotationReason::ProviderChange),
    }
}

fn caller_kind_ok(kind: &str, semantic: bool) -> bool {
    if semantic {
        kind.starts_with(SEMANTIC_KIND_PREFIX) && is_token(kind, MAX_CONTEXT_ENTRY_KIND_CHARS)
    } else {
        HOST_AUTHORITY_KINDS.contains(&kind)
    }
}

fn push_caller_entry<'a>(
    entries: &mut Vec<ContextEntry>,
    caller_kinds: &mut Vec<&'a str>,
    entry: &'a ContextEntryDraft<'a>,
    semantic: bool,
) -> Result<(), StorageError> {
    if !caller_kind_ok(entry.kind, semantic) || caller_kinds.contains(&entry.kind) {
        return Err(StorageError::Handover("context_handover_authority"));
    }
    validate_text("handover_context", entry.content, MAX_CONTEXT_ENTRY_CHARS)?;
    caller_kinds.push(entry.kind);
    entries.push(ContextEntry {
        kind: entry.kind.to_string(),
        content: entry.content.to_string(),
    });
    Ok(())
}

/// Builds the canonical snapshot entries in the recorded fixed order from the
/// authoritative task row, the referenced checkpoint, the latest loop stop and
/// the uncertain/dispatched journal effects (sorted by idempotency key), plus
/// trusted host authority entries and model-supplied `semantic.` entries.
pub(crate) struct SnapshotBuildInput<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub checkpoint_version: u32,
    pub authority_entries: &'a [ContextEntryDraft<'a>],
    pub semantic_entries: &'a [ContextEntryDraft<'a>],
}

/// Adds one builder-owned entry after the strict non-empty/512-character
/// non-control fail-closed check: over-length content is refused
/// `handover_context` instead of being silently truncated (FT-03).
fn push_builder_entry(
    entries: &mut Vec<ContextEntry>,
    kind: &'static str,
    content: &str,
) -> Result<(), StorageError> {
    validate_text("handover_context", content, MAX_CONTEXT_ENTRY_CHARS)?;
    entries.push(ContextEntry {
        kind: kind.into(),
        content: content.to_string(),
    });
    Ok(())
}

/// Sums durable provider-reported token and reported-cost usage of one task
/// from its `cost_evidence_recorded` events. Returns `(records, tokens,
/// cost_micros)`; a malformed payload fails closed.
pub(crate) fn task_loop_usage(
    conn: &rusqlite::Connection,
    project_id: &str,
    task_id: &str,
) -> Result<(u64, u64, u64), StorageError> {
    let mut stmt = conn.prepare(
        "SELECT payload_json FROM events
         WHERE project_id = ?1 AND task_id = ?2 AND type = ?3
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(
        params![
            project_id,
            task_id,
            EventType::CostEvidenceRecorded.as_str()
        ],
        |row| row.get::<_, String>(0),
    )?;
    let mut records = 0u64;
    let mut tokens = 0u64;
    let mut cost_micros = 0u64;
    for row in rows {
        let payload_json = row?;
        let payload = crate::telemetry::parse_payload(&payload_json)?;
        records = records.saturating_add(1);
        if payload.token_label != impkeeper_core::quota::TelemetryLabel::Unknown {
            let sum = |value: Option<u64>| value.unwrap_or(0);
            tokens = tokens.saturating_add(
                sum(payload.input_tokens)
                    .saturating_add(sum(payload.output_tokens))
                    .saturating_add(sum(payload.reasoning_tokens))
                    .saturating_add(sum(payload.cache_read_tokens))
                    .saturating_add(sum(payload.cache_write_tokens)),
            );
        }
        if payload.cost_label != impkeeper_core::quota::TelemetryLabel::Unknown {
            cost_micros = cost_micros.saturating_add(payload.cost_micros.unwrap_or(0));
        }
    }
    Ok((records, tokens, cost_micros))
}

fn append_durable_context_entries(
    tx: &rusqlite::Connection,
    entries: &mut Vec<ContextEntry>,
    input: &SnapshotBuildInput<'_>,
    _checkpoint_state: &Value,
) -> Result<(), StorageError> {
    // Prefer the most recent referenced-or-earlier checkpoint that carries
    // progress or pending work: a fresh handover attempt saves an empty step-1
    // checkpoint that must not discard the plan/pending context of the earlier
    // confirmed attempt across multiple handovers (FT-03).
    let mut history = tx.prepare(
        "SELECT version, state_json FROM checkpoint_history
         WHERE project_id = ?1 AND task_id = ?2 AND version <= ?3
         ORDER BY version DESC LIMIT 16",
    )?;
    let states = history
        .query_map(
            params![
                input.project_id,
                input.task_id,
                i64::from(input.checkpoint_version)
            ],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )?
        .collect::<Result<Vec<_>, _>>()?;
    let list_of = |state: &Value, key: &str| -> String {
        state
            .get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default()
    };
    let mut plan_found: Option<(u32, String, String)> = None;
    let mut pending_found: Option<String> = None;
    for (version, state_json) in &states {
        let Ok(state) = serde_json::from_str::<Value>(state_json) else {
            continue;
        };
        if plan_found.is_none() {
            let progress = list_of(&state, "progress");
            if !progress.is_empty() {
                let next_step = state
                    .get("next_step")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                plan_found = Some((
                    u32::try_from(*version).unwrap_or(input.checkpoint_version),
                    progress,
                    next_step,
                ));
            }
        }
        if pending_found.is_none() {
            let remaining_work = list_of(&state, "remaining_work");
            let pending_approvals = list_of(&state, "pending_approvals");
            if !remaining_work.is_empty() || !pending_approvals.is_empty() {
                pending_found = Some(format!(
                    "remaining_work={remaining_work};pending_approvals={pending_approvals}"
                ));
            }
        }
        if plan_found.is_some() && pending_found.is_some() {
            break;
        }
    }
    if let Some((version, progress, next_step)) = plan_found {
        push_builder_entry(
            entries,
            "plan",
            &format!("checkpoint={version};progress={progress};next_step={next_step}"),
        )?;
    }
    if let Some(pending) = pending_found {
        push_builder_entry(entries, "pending_work", &pending)?;
    }
    let mut stmt = tx.prepare(
        "SELECT idem_key, state, receipt_json FROM journal
         WHERE project_id = ?1 AND task_id = ?2
           AND state IN ('confirmed', 'reconciled') AND receipt_json IS NOT NULL
         ORDER BY idem_key ASC",
    )?;
    let receipts = stmt
        .query_map(params![input.project_id, input.task_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (idem_key, state, receipt_json) in receipts {
        let receipt: Value = serde_json::from_str(&receipt_json)
            .map_err(|_| StorageError::Handover("handover_context"))?;
        if let Some(patch) = receipt.get("repository_patch") {
            let changes = patch
                .get("changes")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            push_builder_entry(
                entries,
                "tool_receipt",
                &format!(
                    "idem={idem_key};tool=apply_repository_patch;state={state};changes={}",
                    changes.len()
                ),
            )?;
            let paths = changes
                .iter()
                .filter_map(|change| {
                    Some(format!(
                        "{}:{}:{}",
                        change.get("path")?.as_str()?,
                        change.get("kind")?.as_str()?,
                        change.get("change_id")?.as_str()?
                    ))
                })
                .collect::<Vec<_>>()
                .join("|");
            let diff_bytes = patch
                .get("diff")
                .and_then(Value::as_str)
                .map_or(0, str::len);
            let truncated = patch
                .get("truncated")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            push_builder_entry(
                entries,
                "diff_reference",
                &format!(
                    "idem={idem_key};changes={};paths={paths};diff_bytes={diff_bytes};truncated={truncated}",
                    changes.len()
                ),
            )?;
        } else if let Some(cargo) = receipt.get("cargo_command") {
            let command = cargo.get("command").and_then(Value::as_str).unwrap_or("");
            let status = cargo.get("status").and_then(Value::as_str).unwrap_or("");
            let exit_code = cargo.get("exit_code").and_then(Value::as_i64).unwrap_or(0);
            let diagnostics_bytes = cargo
                .get("diagnostics_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let diagnostics_truncated = cargo
                .get("diagnostics_truncated")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            push_builder_entry(
                entries,
                "tool_receipt",
                &format!(
                    "idem={idem_key};tool=run_cargo_command;state={state};command={command};status={status}"
                ),
            )?;
            push_builder_entry(
                entries,
                "test_result",
                &format!(
                    "idem={idem_key};command={command};status={status};exit_code={exit_code};diagnostics_bytes={diagnostics_bytes};diagnostics_truncated={diagnostics_truncated}"
                ),
            )?;
        } else if receipt.get("repository_read").is_some() {
            push_builder_entry(
                entries,
                "tool_receipt",
                &format!("idem={idem_key};tool=read_repository_file;state={state}"),
            )?;
        } else if receipt.get("report").is_some() {
            push_builder_entry(
                entries,
                "tool_receipt",
                &format!("idem={idem_key};tool=read_test_report;state={state}"),
            )?;
        }
    }
    let (records, tokens, cost_micros) = task_loop_usage(tx, input.project_id, input.task_id)?;
    if records > 0 {
        let tokens_remaining = impkeeper_core::TOOL_LOOP_TOKEN_BUDGET.saturating_sub(tokens);
        let cost_remaining =
            impkeeper_core::TOOL_LOOP_COST_BUDGET_MICROS.saturating_sub(cost_micros);
        push_builder_entry(
            entries,
            "remaining_budget",
            &format!(
                "tokens_used={tokens};tokens_remaining={tokens_remaining};cost_micros_used={cost_micros};cost_micros_remaining={cost_remaining};source=durable_cost_evidence"
            ),
        )?;
    }
    Ok(())
}

fn build_snapshot_entries(
    tx: &rusqlite::Connection,
    task: &crate::db::Task,
    input: &SnapshotBuildInput<'_>,
) -> Result<Vec<ContextEntry>, StorageError> {
    let mut entries = Vec::new();
    entries.push(ContextEntry {
        kind: "task_status".into(),
        content: format!(
            "status={};attempt={};step={};version={}",
            task.status.as_str(),
            task.attempt,
            task.step,
            task.version
        ),
    });
    let (checkpoint_step, checkpoint_state_json): (i64, String) = tx.query_row(
        "SELECT step, state_json FROM checkpoint_history
         WHERE project_id = ?1 AND task_id = ?2 AND version = ?3",
        params![
            input.project_id,
            input.task_id,
            i64::from(input.checkpoint_version)
        ],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let checkpoint_state: Value = serde_json::from_str(&checkpoint_state_json)
        .map_err(|_| StorageError::Handover("handover_context"))?;
    entries.push(ContextEntry {
        kind: "checkpoint".into(),
        content: format!(
            "version={};step={}",
            input.checkpoint_version, checkpoint_step
        ),
    });
    let mut caller_kinds: Vec<&str> = Vec::new();
    for entry in input.authority_entries {
        push_caller_entry(&mut entries, &mut caller_kinds, entry, false)?;
    }
    let mut stmt = tx.prepare(
        "SELECT idem_key, effect_id, state FROM journal
         WHERE project_id = ?1 AND task_id = ?2
           AND state IN ('dispatched', 'uncertain')
         ORDER BY idem_key ASC",
    )?;
    let effects = stmt
        .query_map(params![input.project_id, input.task_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (idem_key, effect_id, state) in effects {
        let content = format!("idem={idem_key};effect={effect_id};state={state}");
        validate_text("handover_context", &content, MAX_CONTEXT_ENTRY_CHARS)?;
        entries.push(ContextEntry {
            kind: "uncertain_effect".into(),
            content,
        });
    }
    let loop_stop: Option<(i64, i64, String)> = tx
        .query_row(
            "SELECT ordinal, attempt, trigger FROM loop_stops
             WHERE project_id = ?1 AND task_id = ?2
             ORDER BY ordinal DESC LIMIT 1",
            params![input.project_id, input.task_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    if let Some((ordinal, attempt, trigger)) = loop_stop {
        let content = format!("ordinal={ordinal};attempt={attempt};trigger={trigger}");
        validate_text("handover_context", &content, MAX_CONTEXT_ENTRY_CHARS)?;
        entries.push(ContextEntry {
            kind: "loop_stop".into(),
            content,
        });
    }
    append_durable_context_entries(tx, &mut entries, input, &checkpoint_state)?;
    for entry in input.semantic_entries {
        push_caller_entry(&mut entries, &mut caller_kinds, entry, true)?;
    }
    if entries.is_empty() || entries.len() > MAX_CONTEXT_ENTRIES {
        return Err(StorageError::Handover("handover_context"));
    }
    Ok(entries)
}

fn redact_entries(
    redactor: &dyn PayloadRedactor,
    entries: &[ContextEntry],
) -> Result<Vec<ContextEntry>, StorageError> {
    let mut redacted_entries = Vec::with_capacity(entries.len());
    for entry in entries {
        let kind = redact_unchanged(redactor, &entry.kind)?;
        let content = redact_text(redactor, &entry.content)?;
        validate_text("handover_redaction", &content, MAX_CONTEXT_ENTRY_CHARS)?;
        // A redactor that would rewrite its own output is not fail-closed.
        if redact_text(redactor, &content)? != content {
            return Err(StorageError::Handover("handover_redaction"));
        }
        redacted_entries.push(ContextEntry { kind, content });
    }
    Ok(redacted_entries)
}

fn redact_loss_notes(
    redactor: &dyn PayloadRedactor,
    loss_notes: &[String],
) -> Result<Vec<String>, StorageError> {
    let mut redacted_notes = Vec::with_capacity(loss_notes.len());
    for note in loss_notes {
        let redacted = redact_text(redactor, note)?;
        validate_text("handover_redaction", &redacted, MAX_LOSS_NOTE_CHARS)?;
        if redact_text(redactor, &redacted)? != redacted {
            return Err(StorageError::Handover("handover_redaction"));
        }
        redacted_notes.push(redacted);
    }
    Ok(redacted_notes)
}

fn rotation_payload(
    rotation_seq: u32,
    reason: RotationReason,
    compression_requests: u32,
    resource: RotationResource,
    actor: &str,
    note: &str,
) -> Value {
    json!({
        "rotation_seq": i64::from(rotation_seq),
        "reason": reason.as_str(),
        "compression_requests": i64::from(compression_requests),
        "tokens_before": resource.tokens_before as i64,
        "tokens_after": resource.tokens_after as i64,
        "actor": actor,
        "note": note,
    })
}

/// Redacted canonical snapshot plus its protected-context floor.
pub(crate) struct PreparedContextSnapshot {
    pub entries: Vec<ContextEntry>,
    pub loss_notes: Vec<String>,
    pub floor: u64,
}

/// Validated rotation coordinates and the redacted `context_rotated` payload.
pub(crate) struct PreparedRotation {
    pub rotation_seq: u32,
    pub previous_counter: u32,
    pub payload: Value,
    pub payload_json: String,
}

/// Builds the canonical snapshot entries in the recorded fixed order and
/// validates loss notes, fail-closed redaction and the protected-context floor.
/// Shared by `context_handover_task` and the atomic failover handover build.
pub(crate) fn prepare_canonical_snapshot(
    conn: &rusqlite::Connection,
    task: &crate::db::Task,
    input: &SnapshotBuildInput<'_>,
    loss_notes: &[&str],
    target_context_tokens: Option<u64>,
    redactor: &dyn PayloadRedactor,
) -> Result<PreparedContextSnapshot, StorageError> {
    let entries = build_snapshot_entries(conn, task, input)?;
    if loss_notes.len() > MAX_LOSS_NOTES {
        return Err(StorageError::Handover("handover_context"));
    }
    let mut raw_notes = Vec::with_capacity(loss_notes.len());
    for note in loss_notes {
        validate_text("handover_context", note, MAX_LOSS_NOTE_CHARS)?;
        raw_notes.push((*note).to_string());
    }
    let redacted_entries = redact_entries(redactor, &entries)?;
    let redacted_loss_notes = redact_loss_notes(redactor, &raw_notes)?;
    let floor = protected_context_floor(&redacted_entries);
    if target_context_tokens.is_none_or(|capacity| capacity < floor) {
        return Err(StorageError::Handover("handover_context_too_small"));
    }
    Ok(PreparedContextSnapshot {
        entries: redacted_entries,
        loss_notes: redacted_loss_notes,
        floor,
    })
}

/// Computes the next rotation sequence, the compression counter value and the
/// redacted rotation payload for a caller-supplied `context_rotated` record.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_rotation(
    conn: &rusqlite::Connection,
    project_id: &str,
    task_id: &str,
    reason: RotationReason,
    resource: RotationResource,
    actor: &str,
    note: &str,
    redactor: &dyn PayloadRedactor,
) -> Result<PreparedRotation, StorageError> {
    let previous_counter = Database::compression_count(conn, project_id, task_id)?;
    let next_rotation_seq: i64 = conn.query_row(
        "SELECT COALESCE(MAX(rotation_seq), 0) + 1 FROM context_rotations
         WHERE project_id = ?1 AND task_id = ?2",
        params![project_id, task_id],
        |row| row.get(0),
    )?;
    let rotation_seq =
        u32::try_from(next_rotation_seq).map_err(|_| StorageError::Context("context_rotation"))?;
    let payload = rotation_payload(
        rotation_seq,
        reason,
        previous_counter,
        resource,
        actor,
        note,
    );
    if redactor
        .redact(&payload)
        .map_err(|_| StorageError::Handover("handover_redaction"))?
        != payload
    {
        return Err(StorageError::Handover("handover_redaction"));
    }
    let payload_json = serde_json::to_string(&payload)?;
    Ok(PreparedRotation {
        rotation_seq,
        previous_counter,
        payload,
        payload_json,
    })
}

pub(crate) fn next_snapshot_version(
    conn: &rusqlite::Connection,
    project_id: &str,
    task_id: &str,
) -> Result<u32, StorageError> {
    let next_snapshot: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) + 1 FROM task_context_snapshots
         WHERE project_id = ?1 AND task_id = ?2",
        params![project_id, task_id],
        |row| row.get(0),
    )?;
    u32::try_from(next_snapshot)
        .map_err(|_| StorageError::InvalidStoredValue("context_version".into()))
}

/// Writes the next canonical snapshot, one rotation row, the compression
/// counter reset and one `context_rotated` event at the transition task
/// version inside the caller's immediate transaction.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_canonical_rotation_tx(
    tx: &rusqlite::Transaction<'_>,
    project_id: &str,
    task_id: &str,
    new_version: u32,
    snapshot_version: u32,
    reason: RotationReason,
    resource: RotationResource,
    actor: &str,
    note: &str,
    snapshot: &PreparedContextSnapshot,
    rotation: &PreparedRotation,
    now: i64,
) -> Result<(TaskContextSnapshot, ContextRotation), StorageError> {
    let entries_json = serde_json::to_string(&snapshot.entries)?;
    let loss_notes_json = serde_json::to_string(&snapshot.loss_notes)?;
    tx.execute(
        "INSERT INTO task_context_snapshots
            (project_id, task_id, version, entries_json, loss_notes_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            project_id,
            task_id,
            i64::from(snapshot_version),
            entries_json,
            loss_notes_json,
            now
        ],
    )?;
    tx.execute(
        "INSERT INTO context_rotations
            (project_id, task_id, rotation_seq, reason, compression_requests,
             tokens_before, tokens_after, actor, note, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            project_id,
            task_id,
            i64::from(rotation.rotation_seq),
            reason.as_str(),
            i64::from(rotation.previous_counter),
            resource.tokens_before as i64,
            resource.tokens_after as i64,
            actor,
            note,
            now
        ],
    )?;
    tx.execute(
        "INSERT INTO context_rotation_state
            (project_id, task_id, compression_requests, updated_at)
         VALUES (?1, ?2, 0, ?3)
         ON CONFLICT(project_id, task_id) DO UPDATE SET
            compression_requests = 0,
            updated_at = excluded.updated_at",
        params![project_id, task_id, now],
    )?;
    insert_event_row_tx(
        tx,
        project_id,
        task_id,
        EventType::ContextRotated,
        rotation.payload.clone(),
        &rotation.payload_json,
        new_version,
        now,
    )?;
    let task_snapshot = TaskContextSnapshot {
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        version: snapshot_version,
        entries: snapshot.entries.clone(),
        loss_notes: snapshot.loss_notes.clone(),
        created_at: now,
    };
    let context_rotation = ContextRotation {
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        rotation_seq: rotation.rotation_seq,
        reason,
        compression_requests: rotation.previous_counter,
        tokens_before: resource.tokens_before,
        tokens_after: resource.tokens_after,
        actor: actor.to_string(),
        note: Some(note.to_string()),
        created_at: now,
    };
    Ok((task_snapshot, context_rotation))
}

impl Database {
    /// Explicit trusted-host combined context rotation and session handover:
    /// builds the canonical provider-neutral snapshot from authoritative
    /// runtime records plus bounded authority/semantic entries and loss notes,
    /// validates every field and the protected-context floor before any write,
    /// then commits snapshot, rotation, counter reset, handover attempt and
    /// the `context_rotated`, `task_handover_recorded` and
    /// `task_status_changed` events in one immediate transaction.
    pub fn context_handover_task(
        &mut self,
        draft: ContextHandoverDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ContextHandoverOutcome, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_handover_schema(&tx)?;
        require_context_engine_schema(&tx)?;
        validate_context_identity(draft.project_id, draft.task_id)?;
        identity_redaction_unchecked(redactor, draft.project_id, draft.task_id, &[])?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let task = load_task(&tx, draft.project_id, draft.task_id)?;
        if task.version != draft.expected_task_version {
            return Err(StorageError::VersionConflict {
                task_id: task.task_id.clone(),
                expected: draft.expected_task_version,
                found: task.version,
            });
        }
        crate::emergency_stop::require_task_emergency_clear(&tx, draft.project_id, draft.task_id)?;
        require_handover_task_state(&tx, &task)?;
        let kind = validate_handover_envelope(&HandoverEnvelope {
            kind: draft.kind,
            source_provider: draft.source_provider,
            source_model: draft.source_model,
            target_provider: draft.target_provider,
            target_model: draft.target_model,
            source_session: draft.source_session,
            target_session: draft.target_session,
            actor: draft.actor,
        })?;
        if draft.checkpoint_version == 0
            || !checkpoint_exists(
                &tx,
                draft.project_id,
                draft.task_id,
                draft.checkpoint_version,
            )?
        {
            return Err(StorageError::Handover("handover_checkpoint_missing"));
        }
        if !rotation_reason_allowed(kind, draft.rotation_reason) {
            return Err(StorageError::Context("context_handover_rotation"));
        }
        draft
            .resource
            .validate()
            .map_err(|_| StorageError::Context("context_rotation"))?;
        let input = SnapshotBuildInput {
            project_id: draft.project_id,
            task_id: draft.task_id,
            checkpoint_version: draft.checkpoint_version,
            authority_entries: draft.authority_entries,
            semantic_entries: draft.semantic_entries,
        };
        let snapshot = prepare_canonical_snapshot(
            &tx,
            &task,
            &input,
            draft.loss_notes,
            draft.target_context_tokens,
            redactor,
        )?;
        validate_text("handover_note", draft.note, MAX_HANDOVER_NOTE_CHARS)?;
        let note = redact_text(redactor, draft.note)?;
        validate_text("handover_redaction", &note, MAX_HANDOVER_NOTE_CHARS)?;
        redact_unchanged(redactor, draft.actor)?;
        redact_unchanged(redactor, kind.as_str())?;
        for token in [
            draft.source_provider,
            draft.source_model,
            draft.target_provider,
            draft.target_model,
            draft.source_session,
            draft.target_session,
        ] {
            redact_unchanged(redactor, token)?;
        }
        let rotation = prepare_rotation(
            &tx,
            draft.project_id,
            draft.task_id,
            draft.rotation_reason,
            draft.resource,
            draft.actor,
            &note,
            redactor,
        )?;
        let snapshot_version = next_snapshot_version(&tx, draft.project_id, draft.task_id)?;
        let now = clock.now_unix_seconds();
        let new_version = task.version + 1;
        let (task_snapshot, context_rotation) = write_canonical_rotation_tx(
            &tx,
            draft.project_id,
            draft.task_id,
            new_version,
            snapshot_version,
            draft.rotation_reason,
            draft.resource,
            draft.actor,
            &note,
            &snapshot,
            &rotation,
            now,
        )?;
        let handover_draft = HandoverDraft {
            project_id: draft.project_id,
            task_id: draft.task_id,
            expected_task_version: draft.expected_task_version,
            kind: draft.kind,
            source_provider: draft.source_provider,
            source_model: draft.source_model,
            target_provider: draft.target_provider,
            target_model: draft.target_model,
            source_session: draft.source_session,
            target_session: draft.target_session,
            checkpoint_version: draft.checkpoint_version,
            context_version: snapshot_version,
            target_context_tokens: draft.target_context_tokens,
            actor: draft.actor,
            note: &note,
        };
        let outcome: HandoverOutcome = write_handover_tx(
            &tx,
            &task,
            &handover_draft,
            kind,
            note.clone(),
            now,
            redactor,
        )?;
        tx.commit()?;
        Ok(ContextHandoverOutcome {
            snapshot: task_snapshot,
            rotation: context_rotation,
            handover: outcome.handover,
            task: outcome.task,
            attempt: outcome.attempt,
            protected_context_floor: snapshot.floor,
        })
    }

    /// Durable provider-reported token and reported-cost usage of one task
    /// from its `cost_evidence_recorded` events, as `(tokens, cost_micros)`.
    /// Read-only; used by the runner to derive the real remaining tool-loop
    /// budget carried by `DispatchControls` and the handover snapshot.
    pub fn task_loop_budget_usage(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<(u64, u64), StorageError> {
        let (_, tokens, cost_micros) = task_loop_usage(&self.conn, project_id, task_id)?;
        Ok((tokens, cost_micros))
    }

    /// Read-only continuation after an authorized provider/model switch: reads
    /// the latest recorded handover, verifies the requested target route and
    /// the reference-only handover attempt, then returns the stored canonical
    /// entries, loss notes and references if the target capacity holds the
    /// protected context floor. No provider cache, session or reasoning handle
    /// is consulted, and no task state changes.
    pub fn context_continuation(
        &self,
        project_id: &str,
        task_id: &str,
        target_provider: &str,
        target_model: &str,
        target_context_tokens: Option<u64>,
    ) -> Result<ContextContinuation, StorageError> {
        require_handover_schema(&self.conn)?;
        require_context_engine_schema(&self.conn)?;
        validate_context_identity(project_id, task_id)?;
        if !is_token(target_provider, MAX_HANDOVER_ROUTE_CHARS)
            || !is_token(target_model, MAX_HANDOVER_ROUTE_CHARS)
        {
            return Err(StorageError::Context("context_continuation_route"));
        }
        let task = load_task(&self.conn, project_id, task_id)?;
        let handover = latest_handover_conn(&self.conn, project_id, task_id)?
            .ok_or(StorageError::Context("context_continuation_missing"))?;
        if handover.target_provider != target_provider || handover.target_model != target_model {
            return Err(StorageError::Context("context_continuation_route"));
        }
        let latest_number: Option<i64> = self
            .conn
            .query_row(
                "SELECT attempt_number FROM task_attempts
                 WHERE project_id = ?1 AND task_id = ?2
                 ORDER BY attempt_number DESC LIMIT 1",
                params![project_id, task_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(latest_number) = latest_number else {
            return Err(StorageError::Context("context_continuation_attempt"));
        };
        let attempt_number = u32::try_from(latest_number)
            .map_err(|_| StorageError::InvalidStoredValue("attempt_number".into()))?;
        let attempt = load_attempt_tx(&self.conn, task_id, attempt_number)
            .map_err(|_| StorageError::Context("context_continuation_attempt"))?;
        let references_ok = attempt.settings.as_object().is_some_and(|settings| {
            settings.len() == 3
                && settings.get("handover_seq").and_then(Value::as_u64)
                    == Some(u64::from(handover.handover_seq))
                && settings.get("checkpoint_version").and_then(Value::as_u64)
                    == Some(u64::from(handover.checkpoint_version))
                && settings.get("context_version").and_then(Value::as_u64)
                    == Some(u64::from(handover.context_version))
        });
        if attempt.mode != AttemptMode::Handover
            || attempt.handover_seq != Some(handover.handover_seq)
            || attempt.attempt_number != task.attempt
            || !references_ok
        {
            return Err(StorageError::Context("context_continuation_attempt"));
        }
        let snapshot =
            load_context_snapshot_conn(&self.conn, project_id, task_id, handover.context_version)?
                .ok_or(StorageError::Handover("handover_context_missing"))?;
        let floor = protected_context_floor(&snapshot.entries);
        if target_context_tokens.is_none_or(|capacity| capacity < floor) {
            return Err(StorageError::Handover("handover_context_too_small"));
        }
        Ok(ContextContinuation {
            project_id: project_id.to_string(),
            task_id: task_id.to_string(),
            handover_seq: handover.handover_seq,
            kind: handover.kind,
            target_provider: handover.target_provider,
            target_model: handover.target_model,
            checkpoint_version: handover.checkpoint_version,
            context_version: handover.context_version,
            protected_context_floor: floor,
            entries: snapshot.entries,
            loss_notes: snapshot.loss_notes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_entry_length_bound_fails_closed_instead_of_truncating() {
        let mut entries = Vec::new();
        let exact = "a".repeat(MAX_CONTEXT_ENTRY_CHARS);
        push_builder_entry(&mut entries, "plan", &exact).expect("exactly 512 characters accepted");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].content.chars().count(), MAX_CONTEXT_ENTRY_CHARS);
        let over = "a".repeat(MAX_CONTEXT_ENTRY_CHARS + 1);
        assert!(matches!(
            push_builder_entry(&mut entries, "plan", &over),
            Err(StorageError::Handover("handover_context"))
        ));
        assert_eq!(entries.len(), 1, "no truncated entry is pushed");
    }
}
