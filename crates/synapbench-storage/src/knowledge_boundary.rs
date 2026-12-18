//! WP08 slices 4–5: per-project retention policies and purge, authorization-gated
//! project knowledge deletion (including the project's telemetry observations),
//! redacted project export with append-only export audit, boundary settings with
//! opt-out enforcement and the aggregate-only cross-project boundary export.
//!
//! Every call is an explicit trusted-host call, is schema-25 gated (failing
//! closed with `knowledge_schema` on older, partial or drifted schemas) and
//! never calls a provider, model, worker, embedding, vector or network. All
//! multi-statement work runs in one immediate transaction.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_knowledge::{
    AggregateCounts, ExportDecision, IndexExclusion, KNOWLEDGE_LAYER_ORDER, KnowledgeRecord,
    MAX_AGGREGATE_GROUP_SIZE, MAX_AGGREGATE_PROJECTS, MAX_KNOWLEDGE_TOKEN_CHARS, RetentionPolicy,
    count_aggregate_records, export_decision, retention_expiry,
};

use crate::db::Database;
use crate::error::StorageError;
use crate::knowledge::{
    IndexScopeState, load_active_exclusions, load_all_records, load_index_scope_rows,
    redact_unchanged, require_knowledge_schema, validate_identity_token,
    validate_knowledge_identity,
};

const MAX_KNOWLEDGE_ACTOR_CHARS: usize = 128;

fn validate_actor(actor: &str) -> Result<(), StorageError> {
    validate_identity_token("knowledge_identity", actor, MAX_KNOWLEDGE_ACTOR_CHARS)
}

/// New project-scoped APIs operate on real project tokens only: the reserved
/// `global` memory id is refused with `knowledge_identity` so global memory is
/// never purged, deleted or exported by these calls.
fn validate_project_scope(project_id: &str) -> Result<(), StorageError> {
    validate_identity_token("knowledge_identity", project_id, MAX_KNOWLEDGE_TOKEN_CHARS)?;
    if project_id == "global" {
        return Err(StorageError::Knowledge("knowledge_identity"));
    }
    Ok(())
}

fn validate_export_identity(
    project_id: &str,
    export_id: &str,
    actor: &str,
) -> Result<(), StorageError> {
    validate_project_scope(project_id)?;
    validate_knowledge_identity(project_id, export_id)?;
    validate_actor(actor)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetentionPolicyRecord {
    pub project_id: String,
    pub policy: RetentionPolicy,
    pub updated_at: i64,
}

pub struct RetentionPolicyDraft<'a> {
    pub project_id: &'a str,
    pub policy: RetentionPolicy,
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetentionPurgeOutcome {
    pub project_id: String,
    pub policy_applied: bool,
    pub removed_records: usize,
    pub removed_explicit_expiry: usize,
    pub removed_session: usize,
    pub removed_task: usize,
    pub removed_project: usize,
    pub remaining_records: usize,
    pub purged_ids: Vec<String>,
    pub closed_reviews: usize,
    pub declined_promotions: usize,
    pub purged_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectDeletionOutcome {
    pub project_id: String,
    pub deleted_records: usize,
    pub deleted_index_entries: usize,
    pub deleted_index_states: usize,
    pub deleted_exclusions: usize,
    pub deleted_preferences: usize,
    pub deleted_promotion_requests: usize,
    pub deleted_review_requests: usize,
    pub deleted_retention_policy: usize,
    pub deleted_boundary_settings: usize,
    pub deleted_index_telemetry: usize,
    pub deleted_retrieval_telemetry: usize,
    pub deletion_log_entries: usize,
    pub deleted_at: i64,
}

pub struct BoundarySettingsDraft<'a> {
    pub project_id: &'a str,
    pub opted_out: bool,
    pub analytics_consent: bool,
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundarySettingsRecord {
    pub project_id: String,
    pub opted_out: bool,
    pub analytics_consent: bool,
    pub updated_by: Option<String>,
    pub updated_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportAuditRow {
    pub project_id: String,
    pub export_id: String,
    pub kind: String,
    pub actor: String,
    pub record_count: usize,
    pub excluded_count: usize,
    pub exported_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectExportOutcome {
    pub project_id: String,
    pub export_id: String,
    pub exported_records: Vec<KnowledgeRecord>,
    pub excluded_quarantined_count: usize,
    pub excluded_expired_count: usize,
    pub excluded_sensitive_count: usize,
    pub excluded_restricted_count: usize,
    pub index_scopes: Vec<IndexScopeState>,
    pub exclusions: Vec<IndexExclusion>,
    pub audit: ExportAuditRow,
    pub exported_at: i64,
}

pub struct AggregateExportRequest<'a> {
    pub requester_project: &'a str,
    pub export_id: &'a str,
    pub contributing_projects: &'a [&'a str],
    pub min_group_size: Option<u32>,
    pub actor: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AggregateLayerCount {
    pub layer: &'static str,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AggregateExportOutcome {
    pub requester_project: String,
    pub export_id: String,
    pub included_projects: Vec<String>,
    pub excluded_projects: Vec<String>,
    pub below_threshold: bool,
    pub min_group_size: u32,
    pub total_records: u64,
    pub records_by_layer: Vec<AggregateLayerCount>,
    pub verified_records: u64,
    pub unverified_records: u64,
    pub stale_records: u64,
    pub contradicted_records: u64,
    pub audit: Option<ExportAuditRow>,
    pub exported_at: i64,
}

fn load_retention_policy(
    conn: &Connection,
    project_id: &str,
) -> Result<Option<RetentionPolicyRecord>, StorageError> {
    let row: Option<(i64, i64, i64, i64)> = conn
        .query_row(
            "SELECT session_ttl_seconds, task_ttl_seconds, project_ttl_seconds, updated_at
             FROM knowledge_retention_policies WHERE project_id = ?1",
            params![project_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let Some((session, task, project, updated_at)) = row else {
        return Ok(None);
    };
    let stored = || StorageError::Knowledge("knowledge_stored");
    Ok(Some(RetentionPolicyRecord {
        project_id: project_id.to_string(),
        policy: RetentionPolicy {
            session_ttl_seconds: u32::try_from(session).map_err(|_| stored())?,
            task_ttl_seconds: u32::try_from(task).map_err(|_| stored())?,
            project_ttl_seconds: u32::try_from(project).map_err(|_| stored())?,
        },
        updated_at,
    }))
}

fn load_boundary_settings(
    conn: &Connection,
    project_id: &str,
) -> Result<BoundarySettingsRecord, StorageError> {
    let row: Option<(i64, i64, String, i64)> = conn
        .query_row(
            "SELECT opted_out, analytics_consent, updated_by, updated_at
             FROM knowledge_boundary_settings WHERE project_id = ?1",
            params![project_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    Ok(match row {
        Some((opted_out, analytics_consent, updated_by, updated_at)) => BoundarySettingsRecord {
            project_id: project_id.to_string(),
            opted_out: opted_out != 0,
            analytics_consent: analytics_consent != 0,
            updated_by: Some(updated_by),
            updated_at: Some(updated_at),
        },
        None => BoundarySettingsRecord {
            project_id: project_id.to_string(),
            opted_out: false,
            analytics_consent: false,
            updated_by: None,
            updated_at: None,
        },
    })
}

fn export_audit_exists(
    conn: &Connection,
    project_id: &str,
    export_id: &str,
) -> Result<bool, StorageError> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM knowledge_export_audit WHERE project_id = ?1 AND export_id = ?2",
            params![project_id, export_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(exists.is_some())
}

fn insert_export_audit(
    tx: &rusqlite::Transaction<'_>,
    audit: &ExportAuditRow,
) -> Result<(), StorageError> {
    tx.execute(
        "INSERT INTO knowledge_export_audit
            (project_id, export_id, kind, actor, record_count, excluded_count, exported_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            audit.project_id,
            audit.export_id,
            audit.kind,
            audit.actor,
            i64::try_from(audit.record_count)
                .map_err(|_| StorageError::Knowledge("knowledge_input"))?,
            i64::try_from(audit.excluded_count)
                .map_err(|_| StorageError::Knowledge("knowledge_input"))?,
            audit.exported_at,
        ],
    )?;
    Ok(())
}

fn index_scopes_json(scopes: &[IndexScopeState]) -> Vec<Value> {
    scopes
        .iter()
        .map(|scope| {
            json!({
                "branch": scope.branch,
                "worktree": scope.worktree,
                "revision": scope.revision,
                "updated_at": scope.updated_at,
                "entry_count": scope.entry_count,
                "file_count": scope.file_count,
                "symbol_count": scope.symbol_count,
                "exclusion_count": scope.exclusion_count,
            })
        })
        .collect()
}

fn exclusions_json(exclusions: &[IndexExclusion]) -> Vec<Value> {
    exclusions
        .iter()
        .map(|exclusion| {
            json!({
                "path": exclusion.path,
                "reason": exclusion.reason.as_str(),
            })
        })
        .collect()
}

fn aggregate_layer_counts(counts: &AggregateCounts) -> Vec<AggregateLayerCount> {
    KNOWLEDGE_LAYER_ORDER
        .into_iter()
        .enumerate()
        .map(|(index, layer)| AggregateLayerCount {
            layer: layer.as_str(),
            count: counts.by_layer[index],
        })
        .collect()
}

impl Database {
    /// Persists one project's retention TTL policy after schema, identity,
    /// policy bounds and fail-closed redaction validation.
    pub fn set_knowledge_retention_policy(
        &mut self,
        draft: &RetentionPolicyDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<RetentionPolicyRecord, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_project_scope(draft.project_id)?;
        validate_actor(draft.actor)?;
        draft
            .policy
            .validate()
            .map_err(|error| StorageError::Knowledge(error.label()))?;
        let identity = json!({
            "project_id": draft.project_id,
            "actor": draft.actor,
            "session_ttl_seconds": draft.policy.session_ttl_seconds,
            "task_ttl_seconds": draft.policy.task_ttl_seconds,
            "project_ttl_seconds": draft.policy.project_ttl_seconds,
        });
        redact_unchanged(redactor, &identity, "knowledge_redaction")?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO knowledge_retention_policies
                (project_id, session_ttl_seconds, task_ttl_seconds, project_ttl_seconds, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(project_id) DO UPDATE SET
                session_ttl_seconds = excluded.session_ttl_seconds,
                task_ttl_seconds = excluded.task_ttl_seconds,
                project_ttl_seconds = excluded.project_ttl_seconds,
                updated_at = excluded.updated_at",
            params![
                draft.project_id,
                i64::from(draft.policy.session_ttl_seconds),
                i64::from(draft.policy.task_ttl_seconds),
                i64::from(draft.policy.project_ttl_seconds),
                now,
            ],
        )?;
        tx.commit()?;
        Ok(RetentionPolicyRecord {
            project_id: draft.project_id.to_string(),
            policy: draft.policy.clone(),
            updated_at: now,
        })
    }

    /// Read-only lookup of one project's stored retention policy.
    pub fn knowledge_retention_policy(
        &self,
        project_id: &str,
    ) -> Result<Option<RetentionPolicyRecord>, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_project_scope(project_id)?;
        load_retention_policy(&self.conn, project_id)
    }

    /// Deletes every record of one project that is expired at the injected
    /// clock by explicit `expires_at` or the stored retention TTL, appends its
    /// deletion-log row, closes its pending reviews and declines its pending
    /// promotion requests in one immediate transaction. User-authored expiring
    /// records require authorization; a refusal makes no partial purge.
    pub fn apply_knowledge_retention(
        &mut self,
        project_id: &str,
        actor: &str,
        authorized: bool,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<RetentionPurgeOutcome, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_project_scope(project_id)?;
        validate_actor(actor)?;
        let identity = json!({ "project_id": project_id, "actor": actor });
        redact_unchanged(redactor, &identity, "knowledge_redaction")?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let policy = load_retention_policy(&tx, project_id)?;
        let records = load_all_records(&tx, project_id)?;
        let mut expired: Vec<(KnowledgeRecord, &'static str)> = Vec::new();
        for record in records {
            if let Some(reason) =
                retention_expiry(&record, policy.as_ref().map(|row| &row.policy), now)
            {
                if record.user_authored && !authorized {
                    return Err(StorageError::Knowledge(
                        "knowledge_delete_authorization_required",
                    ));
                }
                expired.push((record, reason));
            }
        }
        let mut outcome = RetentionPurgeOutcome {
            project_id: project_id.to_string(),
            policy_applied: policy.is_some(),
            removed_records: expired.len(),
            removed_explicit_expiry: 0,
            removed_session: 0,
            removed_task: 0,
            removed_project: 0,
            remaining_records: 0,
            purged_ids: Vec::with_capacity(expired.len()),
            closed_reviews: 0,
            declined_promotions: 0,
            purged_at: now,
        };
        for (record, reason) in &expired {
            match *reason {
                "explicit_expiry" => outcome.removed_explicit_expiry += 1,
                "retention_session_expired" => outcome.removed_session += 1,
                "retention_task_expired" => outcome.removed_task += 1,
                "retention_project_expired" => outcome.removed_project += 1,
                _ => return Err(StorageError::Knowledge("knowledge_stored")),
            }
            tx.execute(
                "DELETE FROM knowledge_records WHERE project_id = ?1 AND knowledge_id = ?2",
                params![project_id, record.knowledge_id],
            )?;
            tx.execute(
                "INSERT INTO knowledge_deletion_log
                    (project_id, knowledge_id, layer, actor, authorized, deleted_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    project_id,
                    record.knowledge_id,
                    record.layer.as_str(),
                    actor,
                    i64::from(authorized),
                    now,
                ],
            )?;
            outcome.closed_reviews += tx.execute(
                "UPDATE knowledge_review_requests
                 SET status = 'closed',
                     decision = CASE WHEN target_kind = 'sensitive_entry'
                        THEN 'delete_entry' ELSE 'deleted_misplaced' END,
                     actor = ?1,
                     decided_at = ?2
                 WHERE project_id = ?3 AND knowledge_id = ?4 AND status = 'pending'",
                params![actor, now, project_id, record.knowledge_id],
            )?;
            let preference_ids: Vec<String> = {
                let mut stmt = tx.prepare(
                    "SELECT preference_id FROM knowledge_promotion_requests
                     WHERE project_id = ?1 AND knowledge_id = ?2
                       AND status = 'pending' AND preference_id IS NOT NULL
                     ORDER BY preference_id ASC",
                )?;
                let rows: Vec<String> = stmt
                    .query_map(params![project_id, record.knowledge_id], |row| row.get(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            };
            outcome.declined_promotions += tx.execute(
                "UPDATE knowledge_promotion_requests
                 SET status = 'declined', approval_ref = NULL, decided_at = ?1
                 WHERE project_id = ?2 AND knowledge_id = ?3 AND status = 'pending'",
                params![now, project_id, record.knowledge_id],
            )?;
            for preference_id in preference_ids {
                tx.execute(
                    "UPDATE knowledge_preferences
                     SET status = 'declined', updated_at = ?1
                     WHERE project_id = ?2 AND preference_id = ?3
                       AND status = 'pending_global_promotion'",
                    params![now, project_id, preference_id],
                )?;
            }
            outcome.purged_ids.push(record.knowledge_id.clone());
        }
        let remaining: i64 = tx.query_row(
            "SELECT COUNT(*) FROM knowledge_records WHERE project_id = ?1",
            params![project_id],
            |row| row.get(0),
        )?;
        outcome.remaining_records =
            usize::try_from(remaining).map_err(|_| StorageError::Knowledge("knowledge_stored"))?;
        tx.commit()?;
        Ok(outcome)
    }

    /// Deletes every knowledge record, derived index entry, index state,
    /// exclusion, preference, promotion request, review request, retention
    /// policy and boundary setting of one project after requiring
    /// authorization. One deletion-log row is appended per deleted record and
    /// the append-only log, `global` memory and other projects stay untouched.
    pub fn delete_project_knowledge(
        &mut self,
        project_id: &str,
        actor: &str,
        authorized: bool,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ProjectDeletionOutcome, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_project_scope(project_id)?;
        validate_actor(actor)?;
        let identity = json!({ "project_id": project_id, "actor": actor });
        redact_unchanged(redactor, &identity, "knowledge_redaction")?;
        if !authorized {
            return Err(StorageError::Knowledge(
                "knowledge_delete_authorization_required",
            ));
        }
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let records = load_all_records(&tx, project_id)?;
        for record in &records {
            tx.execute(
                "INSERT INTO knowledge_deletion_log
                    (project_id, knowledge_id, layer, actor, authorized, deleted_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    project_id,
                    record.knowledge_id,
                    record.layer.as_str(),
                    actor,
                    1_i64,
                    now,
                ],
            )?;
        }
        let deleted_records = tx.execute(
            "DELETE FROM knowledge_records WHERE project_id = ?1",
            params![project_id],
        )?;
        let deleted_index_entries = tx.execute(
            "DELETE FROM project_index_entries WHERE project_id = ?1",
            params![project_id],
        )?;
        let deleted_index_states = tx.execute(
            "DELETE FROM project_index_state WHERE project_id = ?1",
            params![project_id],
        )?;
        let deleted_exclusions = tx.execute(
            "DELETE FROM knowledge_exclusions WHERE project_id = ?1",
            params![project_id],
        )?;
        let deleted_preferences = tx.execute(
            "DELETE FROM knowledge_preferences WHERE project_id = ?1",
            params![project_id],
        )?;
        let deleted_promotion_requests = tx.execute(
            "DELETE FROM knowledge_promotion_requests WHERE project_id = ?1",
            params![project_id],
        )?;
        let deleted_review_requests = tx.execute(
            "DELETE FROM knowledge_review_requests WHERE project_id = ?1",
            params![project_id],
        )?;
        let deleted_retention_policy = tx.execute(
            "DELETE FROM knowledge_retention_policies WHERE project_id = ?1",
            params![project_id],
        )?;
        let deleted_boundary_settings = tx.execute(
            "DELETE FROM knowledge_boundary_settings WHERE project_id = ?1",
            params![project_id],
        )?;
        let deleted_index_telemetry = tx.execute(
            "DELETE FROM knowledge_index_telemetry WHERE project_id = ?1",
            params![project_id],
        )?;
        let deleted_retrieval_telemetry = tx.execute(
            "DELETE FROM knowledge_retrieval_telemetry WHERE project_id = ?1",
            params![project_id],
        )?;
        tx.commit()?;
        Ok(ProjectDeletionOutcome {
            project_id: project_id.to_string(),
            deleted_records,
            deleted_index_entries,
            deleted_index_states,
            deleted_exclusions,
            deleted_preferences,
            deleted_promotion_requests,
            deleted_review_requests,
            deleted_retention_policy,
            deleted_boundary_settings,
            deleted_index_telemetry,
            deleted_retrieval_telemetry,
            deletion_log_entries: records.len(),
            deleted_at: now,
        })
    }

    /// Persists one project's optional opt-out and opt-in analytics-sharing
    /// setting after schema, identity and fail-closed redaction validation.
    pub fn configure_knowledge_boundary(
        &mut self,
        draft: &BoundarySettingsDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<BoundarySettingsRecord, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_project_scope(draft.project_id)?;
        validate_actor(draft.actor)?;
        let identity = json!({
            "project_id": draft.project_id,
            "actor": draft.actor,
            "opted_out": draft.opted_out,
            "analytics_consent": draft.analytics_consent,
        });
        redact_unchanged(redactor, &identity, "knowledge_redaction")?;
        let now = clock.now_unix_seconds();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO knowledge_boundary_settings
                (project_id, opted_out, analytics_consent, updated_by, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(project_id) DO UPDATE SET
                opted_out = excluded.opted_out,
                analytics_consent = excluded.analytics_consent,
                updated_by = excluded.updated_by,
                updated_at = excluded.updated_at",
            params![
                draft.project_id,
                i64::from(draft.opted_out),
                i64::from(draft.analytics_consent),
                draft.actor,
                now,
            ],
        )?;
        tx.commit()?;
        Ok(BoundarySettingsRecord {
            project_id: draft.project_id.to_string(),
            opted_out: draft.opted_out,
            analytics_consent: draft.analytics_consent,
            updated_by: Some(draft.actor.to_string()),
            updated_at: Some(now),
        })
    }

    /// Read-only boundary settings lookup; an absent row reports both settings
    /// as false with no `updated_by` or `updated_at`.
    pub fn knowledge_boundary_settings(
        &self,
        project_id: &str,
    ) -> Result<BoundarySettingsRecord, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_project_scope(project_id)?;
        load_boundary_settings(&self.conn, project_id)
    }

    /// Redacted, read-only-against-records export of one project's knowledge
    /// with an append-only export-audit row per `(project, export_id)`. Other
    /// projects' rows are never loaded and quarantined, expired, restricted and
    /// (unless opted in) sensitive records are excluded with fixed counters.
    pub fn export_project_knowledge(
        &mut self,
        project_id: &str,
        export_id: &str,
        actor: &str,
        authorized_sensitive: bool,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ProjectExportOutcome, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_export_identity(project_id, export_id, actor)?;
        let identity = json!({
            "project_id": project_id,
            "export_id": export_id,
            "actor": actor,
        });
        redact_unchanged(redactor, &identity, "knowledge_redaction")?;
        let now = clock.now_unix_seconds();
        let records = load_all_records(&self.conn, project_id)?;
        let mut exported_records = Vec::new();
        let mut excluded_quarantined_count = 0usize;
        let mut excluded_expired_count = 0usize;
        let mut excluded_sensitive_count = 0usize;
        let mut excluded_restricted_count = 0usize;
        for record in records {
            match export_decision(&record, project_id, authorized_sensitive, now) {
                ExportDecision::Included => exported_records.push(record),
                ExportDecision::ExcludedQuarantined => excluded_quarantined_count += 1,
                ExportDecision::ExcludedExpired => excluded_expired_count += 1,
                ExportDecision::ExcludedSensitive => excluded_sensitive_count += 1,
                ExportDecision::ExcludedRestricted => excluded_restricted_count += 1,
            }
        }
        let index_scopes = load_index_scope_rows(&self.conn, project_id)?;
        let exclusions = load_active_exclusions(&self.conn, project_id)?;
        let excluded_total = excluded_quarantined_count
            + excluded_expired_count
            + excluded_sensitive_count
            + excluded_restricted_count;
        let payload = json!({
            "project_id": project_id,
            "export_id": export_id,
            "exported_at": now,
            "records": exported_records,
            "index_scopes": index_scopes_json(&index_scopes),
            "exclusions": exclusions_json(&exclusions),
            "excluded_quarantined_count": excluded_quarantined_count,
            "excluded_expired_count": excluded_expired_count,
            "excluded_sensitive_count": excluded_sensitive_count,
            "excluded_restricted_count": excluded_restricted_count,
        });
        redact_unchanged(redactor, &payload, "knowledge_redaction")?;
        let audit = ExportAuditRow {
            project_id: project_id.to_string(),
            export_id: export_id.to_string(),
            kind: "project".to_string(),
            actor: actor.to_string(),
            record_count: exported_records.len(),
            excluded_count: excluded_total,
            exported_at: now,
        };
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if export_audit_exists(&tx, project_id, export_id)? {
            return Err(StorageError::Knowledge("knowledge_export_exists"));
        }
        insert_export_audit(&tx, &audit)?;
        tx.commit()?;
        Ok(ProjectExportOutcome {
            project_id: project_id.to_string(),
            export_id: export_id.to_string(),
            exported_records,
            excluded_quarantined_count,
            excluded_expired_count,
            excluded_sensitive_count,
            excluded_restricted_count,
            index_scopes,
            exclusions,
            audit,
            exported_at: now,
        })
    }

    /// Aggregate-only export for the WP10/WP14 boundary: requires the
    /// requester's own analytics consent, includes only consenting non-opted-out
    /// contributors, suppresses aggregates below an explicit minimum group
    /// size and returns per-layer and verification counts without any
    /// contributing project's records, identifiers, paths, sources or content.
    pub fn export_knowledge_aggregate(
        &mut self,
        request: &AggregateExportRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<AggregateExportOutcome, StorageError> {
        require_knowledge_schema(&self.conn)?;
        validate_export_identity(request.requester_project, request.export_id, request.actor)?;
        let min_group_size = match request.min_group_size {
            None | Some(0) => {
                return Err(StorageError::Knowledge("knowledge_threshold_required"));
            }
            Some(value) if value > MAX_AGGREGATE_GROUP_SIZE => {
                return Err(StorageError::Knowledge("knowledge_input"));
            }
            Some(value) => value,
        };
        if request.contributing_projects.is_empty()
            || request.contributing_projects.len() > MAX_AGGREGATE_PROJECTS
        {
            return Err(StorageError::Knowledge("knowledge_input"));
        }
        let mut contributors: Vec<String> = Vec::with_capacity(request.contributing_projects.len());
        for contributor in request.contributing_projects {
            if *contributor == "global"
                || validate_identity_token(
                    "knowledge_identity",
                    contributor,
                    MAX_KNOWLEDGE_TOKEN_CHARS,
                )
                .is_err()
            {
                return Err(StorageError::Knowledge("knowledge_input"));
            }
            if contributors.iter().any(|existing| existing == contributor) {
                return Err(StorageError::Knowledge("knowledge_input"));
            }
            contributors.push((*contributor).to_string());
        }
        contributors.sort();
        let identity = json!({
            "requester_project": request.requester_project,
            "export_id": request.export_id,
            "actor": request.actor,
            "contributing_projects": contributors,
        });
        redact_unchanged(redactor, &identity, "knowledge_redaction")?;
        let requester_settings = load_boundary_settings(&self.conn, request.requester_project)?;
        if !synapbench_knowledge::analytics_sharing_enabled(
            requester_settings.opted_out,
            requester_settings.analytics_consent,
        ) {
            return Err(StorageError::Knowledge("knowledge_consent_missing"));
        }
        let now = clock.now_unix_seconds();
        let mut included_projects = Vec::new();
        let mut excluded_projects = Vec::new();
        let mut counts = AggregateCounts::default();
        for contributor in &contributors {
            let settings = load_boundary_settings(&self.conn, contributor)?;
            if synapbench_knowledge::analytics_sharing_enabled(
                settings.opted_out,
                settings.analytics_consent,
            ) {
                let records = load_all_records(&self.conn, contributor)?;
                let project_counts = count_aggregate_records(&records, contributor, now);
                counts.add(&project_counts);
                included_projects.push(contributor.clone());
            } else {
                excluded_projects.push(contributor.clone());
            }
        }
        let below_threshold = included_projects.len() < min_group_size as usize;
        if below_threshold {
            return Ok(AggregateExportOutcome {
                requester_project: request.requester_project.to_string(),
                export_id: request.export_id.to_string(),
                included_projects,
                excluded_projects,
                below_threshold: true,
                min_group_size,
                total_records: 0,
                records_by_layer: aggregate_layer_counts(&AggregateCounts::default()),
                verified_records: 0,
                unverified_records: 0,
                stale_records: 0,
                contradicted_records: 0,
                audit: None,
                exported_at: now,
            });
        }
        let records_by_layer = aggregate_layer_counts(&counts);
        let payload = json!({
            "requester_project": request.requester_project,
            "export_id": request.export_id,
            "exported_at": now,
            "included_projects": included_projects,
            "excluded_projects": excluded_projects,
            "included_project_count": included_projects.len(),
            "excluded_project_count": excluded_projects.len(),
            "min_group_size": min_group_size,
            "below_threshold": false,
            "total_records": counts.total_records,
            "records_by_layer": records_by_layer
                .iter()
                .map(|row| json!({ "layer": row.layer, "count": row.count }))
                .collect::<Vec<_>>(),
            "verified_records": counts.verified_records,
            "unverified_records": counts.unverified_records,
            "stale_records": counts.stale_records,
            "contradicted_records": counts.contradicted_records,
        });
        redact_unchanged(redactor, &payload, "knowledge_redaction")?;
        let audit = ExportAuditRow {
            project_id: request.requester_project.to_string(),
            export_id: request.export_id.to_string(),
            kind: "aggregate".to_string(),
            actor: request.actor.to_string(),
            record_count: usize::try_from(counts.total_records)
                .map_err(|_| StorageError::Knowledge("knowledge_stored"))?,
            excluded_count: excluded_projects.len(),
            exported_at: now,
        };
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if export_audit_exists(&tx, request.requester_project, request.export_id)? {
            return Err(StorageError::Knowledge("knowledge_export_exists"));
        }
        insert_export_audit(&tx, &audit)?;
        tx.commit()?;
        Ok(AggregateExportOutcome {
            requester_project: request.requester_project.to_string(),
            export_id: request.export_id.to_string(),
            included_projects,
            excluded_projects,
            below_threshold: false,
            min_group_size,
            total_records: counts.total_records,
            records_by_layer,
            verified_records: counts.verified_records,
            unverified_records: counts.unverified_records,
            stale_records: counts.stale_records,
            contradicted_records: counts.contradicted_records,
            audit: Some(audit),
            exported_at: now,
        })
    }
}
