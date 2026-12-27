//! Competing-write conflict review boundary: explicit exact-scope promotion
//! and discard over durable candidates without automatic winner selection.

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_security::approvals::ApprovalScope;
use impkeeper_security::policy::RiskTier;
use impkeeper_storage::{
    ConflictPromotionDraft, DiscardConflictRequest, EffectReceiver, JournalEntry, JournalState,
    ReadBack, StorageError, WriteCandidate, WriteCandidateInput, WriteConflict, WriteConflictState,
};
use serde_json::json;

use crate::{
    AuthorityStores, Orchestrator, OrchestratorError, TaskAuthorityRefs, evaluate_authority,
};

pub const CONFLICT_TOOL: &str = "conflict";
pub const CONFLICT_OPERATION: &str = "promote";

/// Live WP02 authority context for one explicit conflict promotion. Exact-scope
/// approvals are mandatory; listed grants and credentials are checked as well.
pub struct ConflictPromotionAuthority<'a> {
    pub stores: Option<AuthorityStores<'a>>,
    pub refs: TaskAuthorityRefs,
}

pub struct ConflictPromotionRequest<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_task_version: u32,
    pub attempt: u32,
    pub write_target: &'a str,
    pub base_revision: &'a str,
    pub candidate: &'a str,
    pub actor: &'a str,
    pub authority: ConflictPromotionAuthority<'a>,
}

/// Canonical approval scope for promoting exactly one retained candidate.
pub fn conflict_promotion_approval_scope(
    project_id: &str,
    task_id: &str,
    attempt: u32,
    write_target: &str,
    base_revision: &str,
    candidate: &str,
) -> ApprovalScope {
    ApprovalScope {
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        tool: CONFLICT_TOOL.to_string(),
        operation: CONFLICT_OPERATION.to_string(),
        target: write_target.to_string(),
        parameters: json!({
            "conflict": {
                "attempt": attempt,
                "write_target": write_target,
                "base_revision": base_revision,
            },
            "candidate": candidate,
        }),
        credential_scope: Vec::new(),
        risk: RiskTier::R2Modify,
    }
}

impl Orchestrator {
    pub fn register_write_candidate(
        &mut self,
        input: WriteCandidateInput<'_>,
        clock: &dyn Clock,
    ) -> Result<WriteCandidate, OrchestratorError> {
        Ok(self.db.register_write_candidate(input, clock)?)
    }

    pub fn list_write_candidates(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<WriteCandidate>, OrchestratorError> {
        Ok(self.db.list_write_candidates(project_id, task_id)?)
    }

    pub fn list_write_conflicts(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Vec<WriteConflict>, OrchestratorError> {
        Ok(self.db.list_write_conflicts(project_id, task_id)?)
    }

    pub fn discard_write_conflict(
        &mut self,
        request: DiscardConflictRequest<'_>,
        clock: &dyn Clock,
    ) -> Result<WriteConflict, OrchestratorError> {
        Ok(self.db.discard_write_conflict(request, clock)?)
    }

    /// Explicit owner-authorized promotion of one verified candidate. The
    /// authority check is read-only and runs before any journal or applier
    /// mutation. Exactly one deterministic effect is dispatched; a pre-existing
    /// dispatched intent is reconciled by authoritative read-back instead of
    /// blind redispatch, and withheld/ambiguous read-back moves the task to
    /// `reconciling` without automatic retry.
    pub fn promote_conflict(
        &mut self,
        request: ConflictPromotionRequest<'_>,
        applier: &mut dyn EffectReceiver,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<WriteConflict, OrchestratorError> {
        if let Some(label) = self
            .db
            .emergency_start_block(request.project_id, request.task_id)?
        {
            return Err(OrchestratorError::Storage(StorageError::Emergency(label)));
        }
        check_conflict_promotion_authority(&self.db, &request, clock)?;
        let draft = ConflictPromotionDraft {
            project_id: request.project_id,
            task_id: request.task_id,
            expected_task_version: request.expected_task_version,
            attempt: request.attempt,
            write_target: request.write_target,
            base_revision: request.base_revision,
            candidate: request.candidate,
            actor: request.actor,
        };
        let entry = self.db.begin_conflict_promotion(draft, clock, redactor)?;
        match entry.state {
            JournalState::Prepared => {
                match self
                    .db
                    .try_mark_dispatched(&entry.idem_key, clock, redactor)?
                {
                    Some(dispatched) => {
                        let payload_json = serde_json::to_string(&dispatched.payload)?;
                        match applier.dispatch(
                            &dispatched.idem_key,
                            &dispatched.effect_id,
                            &payload_json,
                        ) {
                            Ok(receipt) => {
                                self.db.confirm_effect(
                                    &dispatched.idem_key,
                                    &receipt,
                                    clock,
                                    redactor,
                                )?;
                            }
                            Err(_) => {
                                self.db.mark_effect_uncertain(
                                    &dispatched.idem_key,
                                    "promotion_dispatch_failed",
                                    clock,
                                    redactor,
                                )?;
                                return Err(OrchestratorError::ReconciliationRequired);
                            }
                        }
                    }
                    None => {
                        let current = self.db.get_journal(&entry.idem_key)?;
                        self.reconcile_promotion_entry(&current, applier, clock, redactor)?;
                    }
                }
            }
            JournalState::Dispatched => {
                let current = self.db.get_journal(&entry.idem_key)?;
                self.reconcile_promotion_entry(&current, applier, clock, redactor)?;
            }
            _ => return Err(StorageError::Conflict("conflict_closed").into()),
        }
        let conflicts = self
            .db
            .list_write_conflicts(request.project_id, request.task_id)?;
        conflicts
            .into_iter()
            .find(|conflict| {
                conflict.attempt == request.attempt
                    && conflict.write_target == request.write_target
                    && conflict.base_revision == request.base_revision
                    && conflict.state == WriteConflictState::Resolved
                    && conflict.promoted_candidate.as_deref() == Some(request.candidate)
            })
            .ok_or_else(|| {
                OrchestratorError::Storage(StorageError::InvalidStoredValue(
                    "promoted conflict".into(),
                ))
            })
    }

    fn reconcile_promotion_entry(
        &mut self,
        entry: &JournalEntry,
        applier: &mut dyn EffectReceiver,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(), OrchestratorError> {
        match entry.state {
            JournalState::Confirmed | JournalState::Reconciled => Ok(()),
            JournalState::Dispatched => match applier.read_back(&entry.idem_key) {
                ReadBack::Applied { receipt } => {
                    self.db
                        .confirm_effect(&entry.idem_key, &receipt, clock, redactor)?;
                    Ok(())
                }
                ReadBack::NotApplied => {
                    self.db
                        .verify_dispatch_gate(&entry.project_id, &entry.task_id)?;
                    let payload_json = serde_json::to_string(&entry.payload)?;
                    match applier.dispatch(&entry.idem_key, &entry.effect_id, &payload_json) {
                        Ok(receipt) => {
                            self.db
                                .confirm_effect(&entry.idem_key, &receipt, clock, redactor)?;
                            Ok(())
                        }
                        Err(_) => {
                            self.db.mark_effect_uncertain(
                                &entry.idem_key,
                                "promotion_dispatch_failed",
                                clock,
                                redactor,
                            )?;
                            Err(OrchestratorError::ReconciliationRequired)
                        }
                    }
                }
                ReadBack::Unavailable => {
                    self.db.mark_effect_uncertain(
                        &entry.idem_key,
                        "read_back_unavailable",
                        clock,
                        redactor,
                    )?;
                    Err(OrchestratorError::ReconciliationRequired)
                }
                ReadBack::Ambiguous => {
                    self.db.mark_effect_uncertain(
                        &entry.idem_key,
                        "read_back_ambiguous",
                        clock,
                        redactor,
                    )?;
                    Err(OrchestratorError::ReconciliationRequired)
                }
            },
            _ => Err(StorageError::Conflict("conflict_closed").into()),
        }
    }
}

fn check_conflict_promotion_authority(
    db: &impkeeper_storage::Database,
    request: &ConflictPromotionRequest<'_>,
    clock: &dyn Clock,
) -> Result<(), OrchestratorError> {
    let expected = conflict_promotion_approval_scope(
        request.project_id,
        request.task_id,
        request.attempt,
        request.write_target,
        request.base_revision,
        request.candidate,
    );
    check_exact_approval(
        db,
        request.project_id,
        request.task_id,
        &request.authority,
        &expected,
        clock,
    )
}

/// Requires at least one live approval and that every listed one matches
/// `expected` exactly.
pub(crate) fn check_exact_approval(
    db: &impkeeper_storage::Database,
    project_id: &str,
    task_id: &str,
    authority: &ConflictPromotionAuthority<'_>,
    expected: &ApprovalScope,
    clock: &dyn Clock,
) -> Result<(), OrchestratorError> {
    let Some(stores) = authority.stores.as_ref() else {
        return Err(OrchestratorError::Authority("authority_missing"));
    };
    if authority.refs.approval_ids.is_empty() {
        return Err(OrchestratorError::Authority("approval_missing"));
    }
    if let Some(label) = evaluate_authority(
        db,
        stores,
        project_id,
        task_id,
        &authority.refs,
        clock.now_unix_seconds(),
    )? {
        return Err(OrchestratorError::Authority(label));
    }
    for approval_id in &authority.refs.approval_ids {
        let Some(approval) = stores.approvals.get(approval_id) else {
            return Err(OrchestratorError::Authority("approval_missing"));
        };
        if &approval.scope != expected {
            return Err(OrchestratorError::Authority("approval_denied"));
        }
    }
    Ok(())
}
