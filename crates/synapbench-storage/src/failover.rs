//! Atomic failover application: records the failover decision together with
//! either the `waiting_for_quota` transition, the provider-neutral `failover`
//! handover, or no task transition at all, in one immediate transaction. No
//! row is partially written and no provider or model is invoked.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_core::task::{ResumePolicy, WaitReason};

use crate::db::{Database, Task, load_task};
use crate::error::StorageError;
use crate::handover::{
    HandoverDraft, HandoverKind, HandoverOutcome, require_handover_schema,
    validate_handover_fields, write_handover_tx,
};
use crate::quota::{
    FailoverDecision, FailoverDecisionDraft, QuotaWaitDraft, build_decision_payload,
    next_decision_seq, require_quota_schema, validate_decision_fields, validate_wait_fields,
    validate_wait_task, write_decision_row_tx, write_wait_tx,
};

/// Handover fields supplied by the trusted host for a failover handover. The
/// kind is always `failover` and the target route comes from the selected
/// decision route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailoverHandoverDraft<'a> {
    pub source_provider: &'a str,
    pub source_model: &'a str,
    pub target_provider: &'a str,
    pub target_model: &'a str,
    pub source_session: &'a str,
    pub target_session: &'a str,
    pub checkpoint_version: u32,
    pub context_version: u32,
    pub target_context_tokens: Option<u64>,
    pub actor: &'a str,
    pub note: &'a str,
}

/// The action applied together with the decision in the same transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FailoverActionDraft<'a> {
    RecordOnly,
    Wait {
        reason: WaitReason,
        resume_policy: ResumePolicy,
        next_eligible_at: Option<i64>,
        wait_source: &'a str,
    },
    Handover(FailoverHandoverDraft<'a>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailoverApplyDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_task_version: u32,
    pub decision: FailoverDecisionDraft<'a>,
    pub action: FailoverActionDraft<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailoverAppliedAction {
    Recorded,
    Waited { task: Task },
    Handover(Box<HandoverOutcome>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FailoverApplication {
    pub decision: FailoverDecision,
    pub action: FailoverAppliedAction,
}

fn retained_checkpoint_exists(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<bool, StorageError> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM checkpoint_history
             WHERE project_id = ?1 AND task_id = ?2
             LIMIT 1",
            params![project_id, task_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

enum Prepared<'a> {
    RecordOnly,
    Wait(QuotaWaitDraft<'a>),
    Handover {
        draft: HandoverDraft<'a>,
        kind: HandoverKind,
        note: String,
    },
}

impl Database {
    /// Atomically records one failover decision and applies its action.
    ///
    /// Fixed validation order: schema (`quota_failover_schema`, plus
    /// `session_handover_schema` for a handover), active emergency stop,
    /// project/task load, current version, unreleased-halt gate, decision
    /// project/task identity (`failover_identity`), decision shape/note and
    /// full payload redaction, then action validation (wait reason/source/
    /// time/status/retained checkpoint or handover status/actor/route/session/
    /// semantics/checkpoint/context/capacity/note/redaction and target route
    /// equality with the selected decision route, `failover_handover_mismatch`).
    /// Every failure rolls back the whole transaction: no decision, action,
    /// attempt, status or event is persisted.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_failover(
        &mut self,
        draft: FailoverApplyDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<FailoverApplication, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_quota_schema(&tx)?;
        if matches!(draft.action, FailoverActionDraft::Handover(_)) {
            require_handover_schema(&tx)?;
        }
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
        if draft.decision.project_id != draft.project_id || draft.decision.task_id != draft.task_id
        {
            return Err(StorageError::Quota("failover_identity"));
        }
        let (decision_note, exclusions) = validate_decision_fields(&draft.decision, redactor)?;
        let now = crate::health::observe_effective_now_if_schema(&tx, clock.now_unix_seconds())?;
        let seq = next_decision_seq(&tx, draft.project_id, draft.task_id)?;
        let payload = build_decision_payload(
            seq,
            &draft.decision,
            &exclusions,
            &decision_note,
            now,
            redactor,
        )?;
        let prepared = match &draft.action {
            FailoverActionDraft::RecordOnly => Prepared::RecordOnly,
            FailoverActionDraft::Wait {
                reason,
                resume_policy,
                next_eligible_at,
                wait_source,
            } => {
                let wait = QuotaWaitDraft {
                    project_id: draft.project_id,
                    task_id: draft.task_id,
                    expected_version: draft.expected_task_version,
                    reason: *reason,
                    resume_policy: *resume_policy,
                    next_eligible_at: *next_eligible_at,
                    wait_source,
                };
                validate_wait_fields(&wait, now)?;
                validate_wait_task(&task, draft.expected_task_version)?;
                if !retained_checkpoint_exists(&tx, draft.project_id, draft.task_id)? {
                    return Err(StorageError::MissingCheckpoint {
                        task_id: draft.task_id.to_string(),
                    });
                }
                Prepared::Wait(wait)
            }
            FailoverActionDraft::Handover(handover) => {
                let selection_matches = matches!(
                    (draft.decision.selected_provider, draft.decision.selected_model),
                    (Some(provider), Some(model))
                        if provider == handover.target_provider && model == handover.target_model
                );
                if !selection_matches {
                    return Err(StorageError::Quota("failover_handover_mismatch"));
                }
                let handover_draft = HandoverDraft {
                    project_id: draft.project_id,
                    task_id: draft.task_id,
                    expected_task_version: draft.expected_task_version,
                    kind: "failover",
                    source_provider: handover.source_provider,
                    source_model: handover.source_model,
                    target_provider: handover.target_provider,
                    target_model: handover.target_model,
                    source_session: handover.source_session,
                    target_session: handover.target_session,
                    checkpoint_version: handover.checkpoint_version,
                    context_version: handover.context_version,
                    target_context_tokens: handover.target_context_tokens,
                    actor: handover.actor,
                    note: handover.note,
                };
                let (kind, note) = validate_handover_fields(&tx, &task, &handover_draft, redactor)?;
                Prepared::Handover {
                    draft: handover_draft,
                    kind,
                    note,
                }
            }
        };

        write_decision_row_tx(&tx, &draft.decision, seq, &payload, task.version, now)?;
        let decision = FailoverDecision {
            project_id: draft.project_id.to_string(),
            task_id: draft.task_id.to_string(),
            seq: seq as u32,
            failure_class: draft.decision.failure_class,
            route_mode: draft.decision.route_mode,
            policy: draft.decision.policy,
            selected_provider: draft.decision.selected_provider.map(str::to_string),
            selected_model: draft.decision.selected_model.map(str::to_string),
            selected_effort: draft.decision.selected_effort.map(str::to_string),
            threshold_stage: draft.decision.threshold_stage,
            paid_fallback_authorized: draft.decision.paid_fallback_authorized,
            paid_fallback_billed: draft.decision.paid_fallback_billed,
            exclusions,
            note: decision_note,
            recorded_at: now,
        };

        let action = match prepared {
            Prepared::RecordOnly => FailoverAppliedAction::Recorded,
            Prepared::Wait(wait) => {
                let updated = write_wait_tx(&tx, &wait, &task, now, redactor)?;
                FailoverAppliedAction::Waited { task: updated }
            }
            Prepared::Handover {
                draft: handover_draft,
                kind,
                note,
            } => {
                let outcome =
                    write_handover_tx(&tx, &task, &handover_draft, kind, note, now, redactor)?;
                FailoverAppliedAction::Handover(Box::new(outcome))
            }
        };
        tx.commit()?;
        Ok(FailoverApplication { decision, action })
    }
}
