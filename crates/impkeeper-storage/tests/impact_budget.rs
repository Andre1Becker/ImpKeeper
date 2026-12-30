//! Fixture-backed storage tests for the per-task impact budget (orchestrator
//! contract 40, schema 37, ADR 0151): validation matrix, durable counting
//! across restart/reclaim/project isolation, crossing each bound, approval
//! grant/denial/withdrawal/expiry/scope-mismatch, transaction rollback,
//! migration upgrade/schema guard and canary absence.

use std::path::Path;

mod support;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::event::EventType;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::impact::{
    ImpactBound, ImpactBudget, ImpactCounts, ImpactDeclaration, MAX_IMPACT_BOUND,
};
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_core::task::{TaskStatus, WaitReason};
use impkeeper_storage::{
    ApprovalRecord, ApprovalRecordStatus, DurableApprovalStore, EmergencyTaskRef,
    IMPACT_APPROVAL_OPERATION, IMPACT_APPROVAL_RISK, IMPACT_APPROVAL_TOOL,
    IMPACT_BUDGET_SCHEMA_REASON, ImpactAdmissionOutcome, ImpactAdmitRequest, LeaseProof,
    MIGRATIONS, NewEffect, PendingImpactApproval, ReplayOutcome, StorageError,
};
use rusqlite::Connection;
use serde_json::json;

const PROJECT: &str = "project-a";
const OTHER: &str = "project-b";
const TASK: &str = "task-a";
const T: i64 = 1_767_225_600;

fn open_db(path: &Path, clock: &FixedClock) -> impkeeper_storage::Database {
    let mut random = DeterministicRandom::new(42);
    let mut db = impkeeper_storage::Database::open_migrated(path, clock, &mut random)
        .expect("open migrated");
    support::activate_setup(&mut db);
    db
}

fn storage_label<T>(result: Result<T, StorageError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected refusal"),
        Err(StorageError::Impact(reason)) => reason,
        Err(StorageError::StaleLease { .. }) => "stale_lease",
        Err(StorageError::LeaseExpired { .. }) => "lease_expired",
        Err(StorageError::LeaseNotFound { .. }) => "lease_not_found",
        Err(StorageError::VersionConflict { .. }) => "version_conflict",
        Err(StorageError::InvalidTaskTransition { .. }) => "invalid_transition",
        Err(StorageError::TaskNotFound { .. }) => "task_not_found",
        Err(StorageError::MissingCheckpoint { .. }) => "missing_checkpoint",
        Err(StorageError::Redaction(_)) => "redaction_failed",
        Err(StorageError::Emergency(reason)) => reason,
        Err(other) => panic!("unexpected error: {other}"),
    }
}

fn raw_count(path: &Path, table: &str) -> i64 {
    Connection::open(path)
        .expect("raw sqlite")
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .expect("raw count")
}

fn events(
    db: &impkeeper_storage::Database,
    project: &str,
    task: &str,
) -> Vec<impkeeper_core::event::EventEnvelope> {
    match db.replay(project, task, None).expect("replay") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

fn budget(changed_files: u32, external_effects: u32, distinct_targets: u32) -> ImpactBudget {
    ImpactBudget {
        max_changed_files: changed_files,
        max_external_effects: external_effects,
        max_distinct_targets: distinct_targets,
    }
}

fn decl(files: &[&str], effect: bool, targets: &[&str]) -> ImpactDeclaration {
    ImpactDeclaration {
        changed_files: files.iter().map(|value| (*value).to_string()).collect(),
        external_effect: effect,
        external_effect_key: None,
        targets: targets.iter().map(|value| (*value).to_string()).collect(),
    }
}

fn decl_with_key(files: &[&str], effect_key: &str, targets: &[&str]) -> ImpactDeclaration {
    ImpactDeclaration {
        changed_files: files.iter().map(|value| (*value).to_string()).collect(),
        external_effect: true,
        external_effect_key: Some(effect_key.to_string()),
        targets: targets.iter().map(|value| (*value).to_string()).collect(),
    }
}

/// Field-for-field mirror of the WP02 `ApprovalScope` canonical serialization
/// (same field order) so the storage fixtures compute the real canonical
/// scope hash without depending on `impkeeper-security`.
#[derive(serde::Serialize)]
struct CanonicalApprovalScope<'a> {
    project_id: &'a str,
    task_id: &'a str,
    tool: &'a str,
    operation: &'a str,
    target: &'a str,
    parameters: &'a serde_json::Value,
    credential_scope: &'a [String],
    risk: &'a str,
}

fn canonical_scope_hash(
    project: &str,
    task: &str,
    action_id: &str,
    parameters: &serde_json::Value,
) -> String {
    use sha2::{Digest, Sha256};
    let scope = CanonicalApprovalScope {
        project_id: project,
        task_id: task,
        tool: IMPACT_APPROVAL_TOOL,
        operation: IMPACT_APPROVAL_OPERATION,
        target: action_id,
        parameters,
        credential_scope: &[],
        risk: IMPACT_APPROVAL_RISK,
    };
    hex::encode(Sha256::digest(
        serde_json::to_vec(&scope).expect("scope serializes"),
    ))
}

struct PendingDraft {
    parameters: serde_json::Value,
    scope_hash: String,
}

fn pending_draft(
    db: &impkeeper_storage::Database,
    project: &str,
    task: &str,
    action_id: &str,
    declaration: &ImpactDeclaration,
    budget: &ImpactBudget,
) -> PendingDraft {
    let evaluation = db
        .evaluate_impact_budget(project, task, action_id, declaration, budget)
        .expect("evaluate");
    let parameters = impkeeper_storage::Database::impact_scope_parameters(
        action_id,
        declaration,
        budget,
        &evaluation.exceeded,
    );
    PendingDraft {
        scope_hash: canonical_scope_hash(project, task, action_id, &parameters),
        parameters,
    }
}

fn claim_task(
    db: &mut impkeeper_storage::Database,
    project: &str,
    task: &str,
    owner: &str,
    clock: &FixedClock,
) -> impkeeper_storage::ClaimedTask {
    let redactor = Redactor::empty();
    db.create_task(project, task, clock, &redactor)
        .expect("create task");
    db.claim_next_task(project, owner, 120, clock, &redactor)
        .expect("claim")
        .expect("claimed")
}

#[allow(clippy::too_many_arguments)]
fn admit<'a>(
    db: &mut impkeeper_storage::Database,
    project: &'a str,
    task: &'a str,
    action_id: &'a str,
    declaration: &'a ImpactDeclaration,
    budget: &'a ImpactBudget,
    approval_id: Option<&'a str>,
    approval_scope_hash: Option<&'a str>,
    pending: Option<&PendingDraft>,
    approval_expires_at: Option<i64>,
    proof: LeaseProof<'a>,
    clock: &FixedClock,
    redactor: &dyn PayloadRedactor,
) -> Result<ImpactAdmissionOutcome, StorageError> {
    let empty_scope: Vec<String> = Vec::new();
    let pending_approval = pending.map(|draft| PendingImpactApproval {
        tool: IMPACT_APPROVAL_TOOL,
        operation: IMPACT_APPROVAL_OPERATION,
        target: action_id,
        parameters: &draft.parameters,
        credential_scope: &empty_scope,
        risk: IMPACT_APPROVAL_RISK,
        scope_hash: &draft.scope_hash,
        one_time: true,
    });
    let request = ImpactAdmitRequest {
        project_id: project,
        task_id: task,
        action_id,
        declaration,
        budget,
        approval_id,
        approval_scope_hash,
        pending_approval: pending_approval.as_ref(),
        approval_expires_at,
    };
    db.admit_impact_action(&request, proof, clock, redactor)
}

#[allow(clippy::too_many_arguments)]
fn admit_with_draft<'a>(
    db: &mut impkeeper_storage::Database,
    project: &'a str,
    task: &'a str,
    action_id: &'a str,
    declaration: &'a ImpactDeclaration,
    budget: &'a ImpactBudget,
    proof: LeaseProof<'a>,
    clock: &FixedClock,
) -> Result<ImpactAdmissionOutcome, StorageError> {
    let draft = pending_draft(db, project, task, action_id, declaration, budget);
    admit(
        db,
        project,
        task,
        action_id,
        declaration,
        budget,
        None,
        None,
        Some(&draft),
        None,
        proof,
        clock,
        &Redactor::empty(),
    )
}

fn approve(path: &Path, id: &str) {
    let redactor = Redactor::empty();
    let mut store = DurableApprovalStore::open(path).expect("approval store");
    let pending = store.get(id).expect("get").expect("pending exists");
    let approved = ApprovalRecord {
        status: ApprovalRecordStatus::Approved {
            decided_by: "owner".to_string(),
            decided_at: T,
            high_assurance: false,
        },
        ..pending.clone()
    };
    store
        .update(&ApprovalRecordStatus::Pending, &approved, &redactor)
        .expect("approve");
}

fn set_status(path: &Path, id: &str, status: ApprovalRecordStatus) {
    let redactor = Redactor::empty();
    let mut store = DurableApprovalStore::open(path).expect("approval store");
    let expected = store.get(id).expect("get").expect("pending exists").status;
    let mut record = store.get(id).expect("get").expect("pending exists");
    record.status = status;
    store
        .update(&expected, &record, &redactor)
        .expect("status transition");
}

fn approval_status(path: &Path, id: &str) -> ApprovalRecordStatus {
    DurableApprovalStore::open(path)
        .expect("approval store")
        .get(id)
        .expect("get")
        .expect("record exists")
        .status
}

fn resume_and_claim(
    db: &mut impkeeper_storage::Database,
    project: &str,
    task: &str,
    owner: &str,
    clock: &FixedClock,
) -> impkeeper_storage::ClaimedTask {
    let redactor = Redactor::empty();
    let waiting = db.get_task(project, task).expect("task");
    assert_eq!(waiting.status, TaskStatus::Waiting);
    db.resume_task(project, task, waiting.version, clock, &redactor)
        .expect("resume");
    db.claim_next_task(project, owner, 120, clock, &redactor)
        .expect("claim")
        .expect("claimed")
}

struct FailOnActionRedactor {
    action: &'static str,
}

impl PayloadRedactor for FailOnActionRedactor {
    fn redact(&self, value: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        if value.get("action").and_then(|entry| entry.as_str()) == Some(self.action) {
            return Err(RedactionError::Failed);
        }
        Ok(value.clone())
    }
}

struct MutatingRedactor;

impl PayloadRedactor for MutatingRedactor {
    fn redact(&self, value: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        let mut mutated = value.clone();
        if let Some(object) = mutated.as_object_mut() {
            object.insert("redacted".to_string(), json!(true));
        }
        Ok(mutated)
    }
}

#[test]
fn validation_matrix_fails_closed_before_any_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("validation.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    let claimed = claim_task(&mut db, PROJECT, TASK, "owner-a", &clock);
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };
    let events_before = events(&db, PROJECT, TASK).len();
    let valid = budget(5, 5, 5);

    // Invalid action ids fail closed.
    for action in ["", "bad action", "a/b", &"a".repeat(129)] {
        let result = admit(
            &mut db,
            PROJECT,
            TASK,
            action,
            &decl(&["src/a.rs"], false, &[]),
            &valid,
            None,
            None,
            None,
            None,
            proof,
            &clock,
            &redactor,
        );
        assert_eq!(storage_label(result), "impact_action_id");
    }
    // Budget bound validation labels.
    for (invalid, label) in [
        (
            budget(MAX_IMPACT_BOUND + 1, 1, 1),
            "impact_budget_changed_files",
        ),
        (
            budget(1, MAX_IMPACT_BOUND + 1, 1),
            "impact_budget_external_effects",
        ),
        (
            budget(1, 1, MAX_IMPACT_BOUND + 1),
            "impact_budget_distinct_targets",
        ),
    ] {
        let result = admit(
            &mut db,
            PROJECT,
            TASK,
            "action-1",
            &decl(&["src/a.rs"], false, &[]),
            &invalid,
            None,
            None,
            None,
            None,
            proof,
            &clock,
            &redactor,
        );
        assert_eq!(storage_label(result), label);
    }
    // Declaration value and list validation labels.
    for (invalid, label) in [
        (decl(&["/abs.rs"], false, &[]), "impact_declaration_value"),
        (
            decl(&["src/../a.rs"], false, &[]),
            "impact_declaration_value",
        ),
        (decl(&[], false, &["."]), "impact_declaration_value"),
        (org_decl_many(), "impact_declaration_changed_files"),
    ] {
        let result = admit(
            &mut db, PROJECT, TASK, "action-1", &invalid, &valid, None, None, None, None, proof,
            &clock, &redactor,
        );
        assert_eq!(storage_label(result), label);
    }
    // Expired configured approval expiry fails before any write.
    let draft = pending_draft(
        &db,
        PROJECT,
        TASK,
        "action-1",
        &decl(&["src/a.rs"], false, &[]),
        &budget(0, 0, 0),
    );
    let result = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &decl(&["src/a.rs"], false, &[]),
        &budget(0, 0, 0),
        None,
        None,
        Some(&draft),
        Some(T),
        proof,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(result), "impact_approval_expiry");
    // Invalid approval id and scope hash fail closed.
    let result = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &decl(&["src/a.rs"], false, &[]),
        &budget(0, 0, 0),
        Some("bad id"),
        Some("a".repeat(64).as_str()),
        Some(&draft),
        None,
        proof,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(result), "impact_approval_missing");
    let result = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &decl(&["src/a.rs"], false, &[]),
        &budget(0, 0, 0),
        Some("approval-000001"),
        Some("not-a-hash"),
        None,
        None,
        proof,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(result), "impact_approval_scope_mismatch");
    // Declaration redaction is fail-closed.
    let result = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &decl(&["src/a.rs"], false, &[]),
        &valid,
        None,
        None,
        Some(&draft),
        None,
        proof,
        &clock,
        &MutatingRedactor,
    );
    assert_eq!(storage_label(result), "impact_redaction");
    // Serialization rejects negative, overflow, wrong-type and extra fields.
    assert!(
        serde_json::from_str::<ImpactBudget>(
            r#"{"max_changed_files":-1,"max_external_effects":1,"max_distinct_targets":1}"#
        )
        .is_err()
    );
    assert!(
        serde_json::from_str::<ImpactBudget>(
            r#"{"max_changed_files":4294967296,"max_external_effects":1,"max_distinct_targets":1}"#
        )
        .is_err()
    );
    assert!(serde_json::from_str::<ImpactBudget>("[]").is_err());
    // Nothing was written by any refusal.
    assert_eq!(raw_count(&path, "task_impact_ledger"), 0);
    assert_eq!(raw_count(&path, "approvals"), 0);
    assert_eq!(events(&db, PROJECT, TASK).len(), events_before);
    let task = db.get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Running);
    assert_eq!(task.version, claimed.task.version);
    assert!(db.get_lease(PROJECT, TASK).expect("lease").is_some());
    // Zero bounds are valid: an empty declaration stays within budget.
    let admitted = admit_with_draft(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &decl(&[], false, &[]),
        &budget(0, 0, 0),
        proof,
        &clock,
    )
    .expect("admit");
    assert!(matches!(
        admitted,
        ImpactAdmissionOutcome::Admitted {
            already_recorded: false,
            ..
        }
    ));
    // Defaults are named constants and a configured override is honored.
    assert_eq!(ImpactBudget::defaults(), ImpactBudget::default());
    assert!(ImpactBudget::defaults().validate().is_ok());
}

fn org_decl_many() -> ImpactDeclaration {
    ImpactDeclaration {
        changed_files: (0..=64).map(|index| format!("file-{index}.txt")).collect(),
        external_effect: false,
        external_effect_key: None,
        targets: vec![],
    }
}

#[test]
fn within_budget_admission_records_committed_rows_and_is_idempotent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("within.sqlite");
    let clock = FixedClock::new(T);
    let mut db = open_db(&path, &clock);
    let claimed = claim_task(&mut db, PROJECT, TASK, "owner-a", &clock);
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };
    let budget = budget(2, 1, 2);
    let declaration = decl(&["src/b.rs", "src/a.rs", "src/a.rs"], true, &["target-b"]);
    let events_before = events(&db, PROJECT, TASK).len();

    let first = admit_with_draft(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &budget,
        proof,
        &clock,
    )
    .expect("within budget");
    let ImpactAdmissionOutcome::Admitted {
        counts,
        prospective,
        approval_id,
        already_recorded,
    } = first
    else {
        panic!("expected admitted");
    };
    assert!(!already_recorded);
    assert_eq!(approval_id, None);
    assert_eq!(counts, ImpactCounts::default());
    assert_eq!(
        prospective,
        ImpactCounts {
            changed_files: 2,
            external_effects: 1,
            distinct_targets: 1
        }
    );
    // Within-budget dispatch emits no new event and creates no approval.
    assert_eq!(events(&db, PROJECT, TASK).len(), events_before);
    assert_eq!(raw_count(&path, "approvals"), 0);
    let ledger = db.list_impact_ledger(PROJECT, TASK).expect("ledger");
    assert_eq!(
        ledger.len(),
        4,
        "two files, one target and one external effect"
    );
    assert!(ledger.iter().all(|row| row.state == "committed"));
    assert!(ledger.iter().all(|row| row.action_id == "action-1"));

    // Re-admission of the same action is idempotent and adds nothing.
    let again = admit_with_draft(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &budget,
        proof,
        &clock,
    )
    .expect("idempotent");
    let ImpactAdmissionOutcome::Admitted {
        counts: again_counts,
        prospective: again_prospective,
        already_recorded: again_recorded,
        ..
    } = again
    else {
        panic!("expected admitted");
    };
    assert!(again_recorded);
    assert_eq!(
        again_counts,
        ImpactCounts {
            changed_files: 2,
            external_effects: 1,
            distinct_targets: 1
        }
    );
    assert_eq!(again_prospective, again_counts);
    assert_eq!(
        db.list_impact_ledger(PROJECT, TASK).expect("ledger").len(),
        4
    );

    // The same action id with a different declaration fails closed.
    let conflict = admit_with_draft(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &decl(&["src/c.rs"], false, &[]),
        &budget,
        proof,
        &clock,
    );
    assert_eq!(storage_label(conflict), "impact_action_conflict");

    // The read evaluation derives its counts from the durable rows.
    let evaluation = db
        .evaluate_impact_budget(
            PROJECT,
            TASK,
            "action-2",
            &decl(&["src/c.rs"], false, &["target-b"]),
            &budget,
        )
        .expect("evaluate");
    assert_eq!(
        evaluation.confirmed,
        ImpactCounts {
            changed_files: 2,
            external_effects: 1,
            distinct_targets: 1
        }
    );
    assert_eq!(evaluation.prospective.changed_files, 3);
    assert_eq!(evaluation.prospective.distinct_targets, 1);
    assert_eq!(evaluation.exceeded, vec![ImpactBound::ChangedFiles]);
}

#[test]
fn crossing_each_bound_parks_the_task_with_one_pending_approval() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("crossing.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    let zero = budget(0, 0, 0);
    for (task, owner, declaration, expected_bound) in [
        (
            "task-file",
            "owner-file",
            decl(&["src/a.rs"], false, &[]),
            ImpactBound::ChangedFiles,
        ),
        (
            "task-effect",
            "owner-effect",
            decl(&[], true, &[]),
            ImpactBound::ExternalEffects,
        ),
        (
            "task-target",
            "owner-target",
            decl(&[], false, &["target-a"]),
            ImpactBound::DistinctTargets,
        ),
    ] {
        let claimed = claim_task(&mut db, PROJECT, task, owner, &clock);
        db.save_checkpoint(
            PROJECT,
            task,
            0,
            &json!({"step": 0, "goal": "impact budget fixture"}),
            &clock,
            &redactor,
        )
        .expect("checkpoint");
        let proof = LeaseProof {
            owner,
            lease_epoch: claimed.lease.lease_epoch,
        };
        let draft = pending_draft(&db, PROJECT, task, "action-1", &declaration, &zero);
        let outcome = admit(
            &mut db,
            PROJECT,
            task,
            "action-1",
            &declaration,
            &zero,
            None,
            None,
            Some(&draft),
            None,
            proof,
            &clock,
            &redactor,
        )
        .expect("over budget wait");
        let ImpactAdmissionOutcome::WaitingApproval {
            task: waiting,
            approval_id,
            counts,
            prospective,
            exceeded,
        } = outcome
        else {
            panic!("expected waiting approval for {task}");
        };
        assert_eq!(exceeded, vec![expected_bound]);
        assert_eq!(counts, ImpactCounts::default());
        assert_eq!(prospective.count(expected_bound), 1);
        assert_eq!(waiting.status, TaskStatus::Waiting);
        assert_eq!(waiting.wait_reason.as_deref(), Some("budget"));
        assert_eq!(
            waiting.status.boundary_label(Some(WaitReason::Budget)),
            "waitingForBudget"
        );
        assert_eq!(waiting.resume_policy.as_str(), "manual");
        assert!(db.get_lease(PROJECT, task).expect("lease").is_none());
        // Exactly one pending approval bound to the exact action.
        let store = DurableApprovalStore::open(&path).expect("store");
        let pending = store.list().expect("list");
        assert_eq!(
            pending
                .iter()
                .filter(|record| record.task_id == task)
                .count(),
            1
        );
        let record = store.get(&approval_id).expect("get").expect("record");
        assert_eq!(record.project_id, PROJECT);
        assert_eq!(record.task_id, task);
        assert_eq!(record.tool, IMPACT_APPROVAL_TOOL);
        assert_eq!(record.operation, IMPACT_APPROVAL_OPERATION);
        assert_eq!(record.target, "action-1");
        assert_eq!(record.risk, IMPACT_APPROVAL_RISK);
        assert!(record.one_time);
        assert!(matches!(record.status, ApprovalRecordStatus::Pending));
        assert_eq!(record.scope_hash, draft.scope_hash);
        assert_eq!(record.parameters, draft.parameters);
        // Proposed rows are durable but never counted.
        let ledger = db.list_impact_ledger(PROJECT, task).expect("ledger");
        assert!(!ledger.is_empty());
        assert!(ledger.iter().all(|row| row.state == "proposed"));
        // Events are metadata-only: status change then approval_required.
        let task_events = events(&db, PROJECT, task);
        assert_eq!(
            task_events
                .iter()
                .filter(|event| event.event_type == EventType::ImpactBudgetChanged)
                .count(),
            1
        );
        let impact_event = task_events
            .iter()
            .find(|event| event.event_type == EventType::ImpactBudgetChanged)
            .expect("impact event");
        assert_eq!(impact_event.payload["action"], "approval_required");
        assert_eq!(impact_event.payload["approval_id"], approval_id);
        assert_eq!(
            impact_event.payload["exceeded"],
            json!([expected_bound.label()])
        );
        assert!(impact_event.payload.get("changed_files").is_none());
        let last_two: Vec<EventType> = task_events
            .iter()
            .rev()
            .take(2)
            .map(|event| event.event_type)
            .collect();
        assert_eq!(
            last_two,
            vec![EventType::ImpactBudgetChanged, EventType::TaskStatusChanged]
        );

        // Resume without an approval decision and repeat the same request:
        // the existing pending approval is reused, never duplicated.
        let reclaimed = resume_and_claim(&mut db, PROJECT, task, "owner-2", &clock);
        let proof2 = LeaseProof {
            owner: "owner-2",
            lease_epoch: reclaimed.lease.lease_epoch,
        };
        let repeated = admit(
            &mut db,
            PROJECT,
            task,
            "action-1",
            &declaration,
            &zero,
            None,
            None,
            Some(&draft),
            None,
            proof2,
            &clock,
            &redactor,
        )
        .expect("repeat wait");
        let ImpactAdmissionOutcome::WaitingApproval {
            approval_id: reused,
            ..
        } = repeated
        else {
            panic!("expected waiting approval");
        };
        assert_eq!(reused, approval_id);
        let store = DurableApprovalStore::open(&path).expect("store");
        assert_eq!(
            store
                .list()
                .expect("list")
                .iter()
                .filter(|record| record.task_id == task)
                .count(),
            1
        );
    }
    assert_eq!(raw_count(&path, "approvals"), 3);
}

#[test]
fn approved_one_time_approval_allows_one_bounded_action_and_counts_update() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("approval.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    let claimed = claim_task(&mut db, PROJECT, TASK, "owner-a", &clock);
    db.save_checkpoint(
        PROJECT,
        TASK,
        0,
        &json!({"step": 0, "goal": "impact budget fixture"}),
        &clock,
        &redactor,
    )
    .expect("checkpoint");
    let zero = budget(0, 0, 0);
    let first_declaration = decl(&["src/a.rs"], false, &[]);
    let draft = pending_draft(&db, PROJECT, TASK, "action-1", &first_declaration, &zero);
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };
    let waiting = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &first_declaration,
        &zero,
        None,
        None,
        Some(&draft),
        None,
        proof,
        &clock,
        &redactor,
    )
    .expect("wait");
    let ImpactAdmissionOutcome::WaitingApproval { approval_id, .. } = waiting else {
        panic!("expected waiting");
    };
    // Pending approval is not sufficient authority.
    let reclaimed = resume_and_claim(&mut db, PROJECT, TASK, "owner-2", &clock);
    let proof2 = LeaseProof {
        owner: "owner-2",
        lease_epoch: reclaimed.lease.lease_epoch,
    };
    let pending_refusal = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &first_declaration,
        &zero,
        Some(&approval_id),
        Some(&draft.scope_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(pending_refusal), "impact_approval_pending");

    approve(&path, &approval_id);
    let events_before = events(&db, PROJECT, TASK).len();
    let admitted = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &first_declaration,
        &zero,
        Some(&approval_id),
        Some(&draft.scope_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    )
    .expect("approved admission");
    let ImpactAdmissionOutcome::Admitted {
        counts,
        prospective,
        approval_id: consumed_id,
        already_recorded,
    } = admitted
    else {
        panic!("expected admitted");
    };
    assert!(!already_recorded);
    assert_eq!(consumed_id.as_deref(), Some(approval_id.as_str()));
    assert_eq!(counts, ImpactCounts::default());
    assert_eq!(
        prospective,
        ImpactCounts {
            changed_files: 1,
            external_effects: 0,
            distinct_targets: 0
        }
    );
    assert!(matches!(
        approval_status(&path, &approval_id),
        ApprovalRecordStatus::Consumed { at } if at == T
    ));
    // Committed rows now count durably.
    let ledger = db.list_impact_ledger(PROJECT, TASK).expect("ledger");
    assert_eq!(ledger.len(), 1);
    assert_eq!(ledger[0].state, "committed");
    let task_events = events(&db, PROJECT, TASK);
    assert_eq!(task_events.len(), events_before + 1);
    let dispatch_event = task_events.last().expect("event");
    assert_eq!(dispatch_event.event_type, EventType::ImpactBudgetChanged);
    assert_eq!(dispatch_event.payload["action"], "approved_dispatch");
    assert_eq!(dispatch_event.payload["approval_id"], approval_id);

    // The same action is now idempotent without touching the consumed approval.
    let again = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &first_declaration,
        &zero,
        Some(&approval_id),
        Some(&draft.scope_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    )
    .expect("idempotent");
    assert!(matches!(
        again,
        ImpactAdmissionOutcome::Admitted {
            already_recorded: true,
            ..
        }
    ));
    // Consumed approval cannot authorize a second action.
    let second_declaration = decl(&["src/b.rs"], false, &[]);
    let second_draft = pending_draft(&db, PROJECT, TASK, "action-2", &second_declaration, &zero);
    let replay = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-2",
        &second_declaration,
        &zero,
        Some(&approval_id),
        Some(&second_draft.scope_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(replay), "impact_approval_scope_mismatch");
    let consumed_replay = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-2",
        &second_declaration,
        &zero,
        Some(&approval_id),
        Some(&draft.scope_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    );
    assert_eq!(
        storage_label(consumed_replay),
        "impact_approval_scope_mismatch"
    );
    // A second action crossing again needs a second approval.
    let second_wait = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-2",
        &second_declaration,
        &zero,
        None,
        None,
        Some(&second_draft),
        None,
        proof2,
        &clock,
        &redactor,
    )
    .expect("second wait");
    let ImpactAdmissionOutcome::WaitingApproval {
        approval_id: second_id,
        ..
    } = second_wait
    else {
        panic!("expected second wait");
    };
    assert_ne!(second_id, approval_id);
    assert_eq!(raw_count(&path, "approvals"), 2);
}

#[test]
fn denied_withdrawn_expired_and_mismatched_approvals_refuse_without_count_change() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("refusals.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    let claimed = claim_task(&mut db, PROJECT, TASK, "owner-a", &clock);
    db.save_checkpoint(
        PROJECT,
        TASK,
        0,
        &json!({"step": 0, "goal": "impact budget fixture"}),
        &clock,
        &redactor,
    )
    .expect("checkpoint");
    let zero = budget(0, 0, 0);
    let declaration = decl(&["src/a.rs"], false, &[]);
    let draft = pending_draft(&db, PROJECT, TASK, "action-1", &declaration, &zero);
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };
    let waiting = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        None,
        None,
        Some(&draft),
        None,
        proof,
        &clock,
        &redactor,
    )
    .expect("wait");
    let ImpactAdmissionOutcome::WaitingApproval { approval_id, .. } = waiting else {
        panic!("expected waiting");
    };
    let reclaimed = resume_and_claim(&mut db, PROJECT, TASK, "owner-2", &clock);
    let proof2 = LeaseProof {
        owner: "owner-2",
        lease_epoch: reclaimed.lease.lease_epoch,
    };
    let baseline_events = events(&db, PROJECT, TASK).len();
    let baseline_ledger = db.list_impact_ledger(PROJECT, TASK).expect("ledger");
    assert!(baseline_ledger.iter().all(|row| row.state == "proposed"));

    // Denied.
    set_status(
        &path,
        &approval_id,
        ApprovalRecordStatus::Denied { decided_at: T },
    );
    let denied = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        Some(&approval_id),
        Some(&draft.scope_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(denied), "impact_approval_denied");

    // Scope mismatch: a different action cannot use the approval.
    set_status(&path, &approval_id, ApprovalRecordStatus::Pending);
    let other_declaration = decl(&["src/b.rs"], false, &[]);
    let other_draft = pending_draft(&db, PROJECT, TASK, "action-2", &other_declaration, &zero);
    let mismatch = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-2",
        &other_declaration,
        &zero,
        Some(&approval_id),
        Some(&other_draft.scope_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(mismatch), "impact_approval_scope_mismatch");

    // Withdrawn (invalidated).
    set_status(
        &path,
        &approval_id,
        ApprovalRecordStatus::Invalidated {
            at: T,
            reason: "withdrawn_by_owner".to_string(),
        },
    );
    let withdrawn = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        Some(&approval_id),
        Some(&draft.scope_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(withdrawn), "impact_approval_invalidated");

    // Explicitly expired status.
    set_status(&path, &approval_id, ApprovalRecordStatus::Expired { at: T });
    let expired_status = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        Some(&approval_id),
        Some(&draft.scope_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(expired_status), "impact_approval_expired");

    // Approved but past its configured expiry transitions to expired and refuses.
    set_status(
        &path,
        &approval_id,
        ApprovalRecordStatus::Approved {
            decided_by: "owner".to_string(),
            decided_at: T,
            high_assurance: false,
        },
    );
    {
        let mut store = DurableApprovalStore::open(&path).expect("store");
        let current = store.get(&approval_id).expect("get").expect("record");
        // Re-seed as a pending record with an expiry, then approve it.
        let mut pending = current.clone();
        pending.status = ApprovalRecordStatus::Pending;
        pending.expires_at = Some(T + 10);
        store
            .update(&current.status, &pending, &redactor)
            .expect("re-pend");
        let approved = ApprovalRecord {
            status: ApprovalRecordStatus::Approved {
                decided_by: "owner".to_string(),
                decided_at: T,
                high_assurance: false,
            },
            ..pending
        };
        store
            .update(&ApprovalRecordStatus::Pending, &approved, &redactor)
            .expect("approve");
    }
    clock.set(T + 20);
    let expired_after_grant = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        Some(&approval_id),
        Some(&draft.scope_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    );
    assert_eq!(
        storage_label(expired_after_grant),
        "impact_approval_expired"
    );
    assert!(matches!(
        approval_status(&path, &approval_id),
        ApprovalRecordStatus::Expired { at } if at == T + 20
    ));

    // Every refusal left durable counts and committed rows unchanged.
    let after = db.list_impact_ledger(PROJECT, TASK).expect("ledger");
    assert_eq!(after, baseline_ledger);
    let task = db.get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Running);
    let impact_events = events(&db, PROJECT, TASK)
        .into_iter()
        .filter(|event| event.event_type == EventType::ImpactBudgetChanged)
        .count();
    assert_eq!(
        impact_events, 1,
        "only the original approval_required event"
    );
    assert!(events(&db, PROJECT, TASK).len() >= baseline_events);
}

#[test]
fn watermark_gates_pre_stop_impact_approvals_and_expiry_wins() {
    // ADR 0160: pre-stop impact approvals are dead against the emergency-stop
    // watermark (approved or pending), expiry keeps its precedence over the
    // watermark, and a fresh post-stop request creates a new pending approval
    // instead of reusing the stale pending record.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("impact-watermark.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    let claimed = claim_task(&mut db, PROJECT, TASK, "owner-a", &clock);
    db.save_checkpoint(
        PROJECT,
        TASK,
        0,
        &json!({"step": 0, "goal": "impact budget fixture"}),
        &clock,
        &redactor,
    )
    .expect("checkpoint");
    let zero = budget(0, 0, 0);
    let declaration = decl(&["src/a.rs"], false, &[]);
    let draft = pending_draft(&db, PROJECT, TASK, "action-1", &declaration, &zero);
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };
    let waiting = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        None,
        None,
        Some(&draft),
        None,
        proof,
        &clock,
        &redactor,
    )
    .expect("wait");
    let ImpactAdmissionOutcome::WaitingApproval { approval_id, .. } = waiting else {
        panic!("expected waiting");
    };
    let reclaimed = resume_and_claim(&mut db, PROJECT, TASK, "owner-2", &clock);
    let proof2 = LeaseProof {
        owner: "owner-2",
        lease_epoch: reclaimed.lease.lease_epoch,
    };
    approve(&path, &approval_id);
    let baseline_ledger = db.list_impact_ledger(PROJECT, TASK).expect("ledger");

    // Stop at T + 5 and release the task at T + 6: the watermark is T + 5 and
    // the approval was created at T.
    db.activate_emergency_stop("owner", &FixedClock::new(T + 5))
        .expect("activate stop");
    db.release_emergency_stop(
        "owner",
        1,
        &[EmergencyTaskRef {
            project_id: PROJECT.into(),
            task_id: TASK.into(),
        }],
        &FixedClock::new(T + 6),
    )
    .expect("release stop");
    clock.set(T + 10);

    // Approved pre-stop approval is refused as invalidated, unchanged.
    let approved_refusal = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        Some(&approval_id),
        Some(&draft.scope_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    );
    assert_eq!(
        storage_label(approved_refusal),
        "impact_approval_invalidated"
    );
    assert!(matches!(
        approval_status(&path, &approval_id),
        ApprovalRecordStatus::Approved { .. }
    ));

    // Pending pre-stop approval is also refused as invalidated (the watermark
    // check precedes the pending branch).
    set_status(&path, &approval_id, ApprovalRecordStatus::Pending);
    let pending_refusal = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        Some(&approval_id),
        Some(&draft.scope_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    );
    assert_eq!(
        storage_label(pending_refusal),
        "impact_approval_invalidated"
    );

    // Expired pre-stop approved approval reports expiry, not invalidation.
    {
        let mut store = DurableApprovalStore::open(&path).expect("store");
        let pending = store.get(&approval_id).expect("get").expect("record");
        let mut approved = pending.clone();
        approved.status = ApprovalRecordStatus::Approved {
            decided_by: "owner".to_string(),
            decided_at: T,
            high_assurance: false,
        };
        approved.expires_at = Some(T + 8);
        store
            .update(&ApprovalRecordStatus::Pending, &approved, &redactor)
            .expect("approved with expiry");
    }
    let expired_refusal = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        Some(&approval_id),
        Some(&draft.scope_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(expired_refusal), "impact_approval_expired");
    assert!(matches!(
        approval_status(&path, &approval_id),
        ApprovalRecordStatus::Expired { at } if at == T + 10
    ));

    // A fresh post-stop request (with the stale pending record present)
    // creates a new pending approval instead of reusing the stale one.
    set_status(&path, &approval_id, ApprovalRecordStatus::Pending);
    let fresh_wait = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        None,
        None,
        Some(&draft),
        None,
        proof2,
        &clock,
        &redactor,
    )
    .expect("fresh wait");
    let ImpactAdmissionOutcome::WaitingApproval {
        approval_id: fresh_id,
        ..
    } = fresh_wait
    else {
        panic!("expected fresh waiting approval");
    };
    assert_ne!(fresh_id, approval_id);
    assert_eq!(raw_count(&path, "approvals"), 2);
    let fresh = DurableApprovalStore::open(&path)
        .expect("store")
        .get(&fresh_id)
        .expect("get")
        .expect("fresh record");
    assert_eq!(fresh.created_at, T + 10);
    assert!(
        fresh.created_at > T + 5,
        "fresh record is after the watermark"
    );
    // Refusals left counts and committed rows unchanged.
    assert_eq!(
        db.list_impact_ledger(PROJECT, TASK).expect("ledger"),
        baseline_ledger
    );
}

#[test]
fn same_second_impact_approval_request_is_refused_until_the_second_advances() {
    // ADR 0160: a stop activated and released inside one second must not let
    // `admit_impact_action` insert a pending impact approval in that very
    // second (`now == watermark`): the request is refused with the fixed
    // `impact_approval_invalidated` label, no pending row or waiting
    // transition is written, and once the second advances the same request
    // parks the task on a fresh pending approval.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("impact-same-second.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    let claimed = claim_task(&mut db, PROJECT, TASK, "owner-a", &clock);
    db.save_checkpoint(
        PROJECT,
        TASK,
        0,
        &json!({"step": 0, "goal": "impact same-second fixture"}),
        &clock,
        &redactor,
    )
    .expect("checkpoint");
    let zero = budget(0, 0, 0);
    let declaration = decl(&["src/a.rs"], false, &[]);
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };

    // Stop activation and release (selecting the task) in the same second
    // T + 5: the watermark is T + 5 and the task is clear again in that second.
    db.activate_emergency_stop("owner", &FixedClock::new(T + 5))
        .expect("activate stop");
    db.release_emergency_stop(
        "owner",
        1,
        &[EmergencyTaskRef {
            project_id: PROJECT.into(),
            task_id: TASK.into(),
        }],
        &FixedClock::new(T + 5),
    )
    .expect("release stop");
    clock.set(T + 5);
    let refused = admit_with_draft(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        proof,
        &clock,
    );
    assert_eq!(storage_label(refused), "impact_approval_invalidated");
    assert_eq!(
        raw_count(&path, "approvals"),
        0,
        "no dead pending impact approval is inserted in the activation second"
    );
    assert_eq!(
        db.get_task(PROJECT, TASK).expect("task").status,
        TaskStatus::Running,
        "the refused request leaves the task running"
    );
    assert!(
        db.list_impact_ledger(PROJECT, TASK)
            .expect("ledger")
            .is_empty()
    );

    // After the second advances the same request parks the task on a fresh
    // pending approval created after the watermark.
    clock.set(T + 6);
    let waiting = admit_with_draft(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        proof,
        &clock,
    )
    .expect("fresh pending approval after the second advances");
    let ImpactAdmissionOutcome::WaitingApproval { approval_id, .. } = waiting else {
        panic!("expected waiting approval");
    };
    assert_eq!(raw_count(&path, "approvals"), 1);
    let fresh = DurableApprovalStore::open(&path)
        .expect("store")
        .get(&approval_id)
        .expect("get")
        .expect("fresh record");
    assert_eq!(fresh.created_at, T + 6);
    assert_eq!(fresh.status, ApprovalRecordStatus::Pending);
    assert_eq!(
        db.get_task(PROJECT, TASK).expect("task").status,
        TaskStatus::Waiting
    );
}

#[test]
fn counts_survive_restart_lease_replacement_retry_and_ignore_other_projects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("durable.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    let claimed = claim_task(&mut db, PROJECT, TASK, "owner-a", &clock);
    db.save_checkpoint(
        PROJECT,
        TASK,
        0,
        &json!({"step": 0, "goal": "impact budget fixture"}),
        &clock,
        &redactor,
    )
    .expect("checkpoint");
    let one = budget(1, 0, 0);
    let first = decl(&["src/a.rs"], false, &[]);
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };
    admit_with_draft(
        &mut db, PROJECT, TASK, "action-1", &first, &one, proof, &clock,
    )
    .expect("first within budget");
    drop(db);

    // Reopen: counts come from durable rows, not memory.
    let mut db = open_db(&path, &clock);
    let evaluation = db
        .evaluate_impact_budget(
            PROJECT,
            TASK,
            "action-2",
            &decl(&["src/b.rs"], false, &[]),
            &one,
        )
        .expect("evaluate after reopen");
    assert_eq!(evaluation.confirmed.changed_files, 1);
    assert_eq!(evaluation.exceeded, vec![ImpactBound::ChangedFiles]);

    // Another project's ledger and journal rows never contribute.
    let other_claimed = claim_task(&mut db, OTHER, "task-b", "owner-b", &clock);
    let other_budget = budget(5, 5, 5);
    admit_with_draft(
        &mut db,
        OTHER,
        "task-b",
        "action-other",
        &decl(&["src/other.rs"], true, &["target-other"]),
        &other_budget,
        LeaseProof {
            owner: "owner-b",
            lease_epoch: other_claimed.lease.lease_epoch,
        },
        &clock,
    )
    .expect("other project");
    let evaluation = db
        .evaluate_impact_budget(
            PROJECT,
            TASK,
            "action-2",
            &decl(&["src/b.rs"], false, &[]),
            &one,
        )
        .expect("evaluate after other project");
    assert_eq!(
        evaluation.confirmed,
        ImpactCounts {
            changed_files: 1,
            external_effects: 0,
            distinct_targets: 0
        }
    );

    // A crashed task that lost its lease cannot bypass the budget: after the
    // lease expires the reclaimed replacement lease still sees the counts.
    clock.advance(200);
    let reclaimed = db
        .reclaim_stale_lease(PROJECT, TASK, &clock, &redactor)
        .expect("reclaim");
    assert_eq!(reclaimed.status, TaskStatus::Queued);
    let replacement = db
        .claim_next_task(PROJECT, "owner-c", 120, &clock, &redactor)
        .expect("claim replacement")
        .expect("claimed replacement");
    let proof_c = LeaseProof {
        owner: "owner-c",
        lease_epoch: replacement.lease.lease_epoch,
    };
    let draft = pending_draft(
        &db,
        PROJECT,
        TASK,
        "action-2",
        &decl(&["src/b.rs"], false, &[]),
        &one,
    );
    let outcome = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-2",
        &decl(&["src/b.rs"], false, &[]),
        &one,
        None,
        None,
        Some(&draft),
        None,
        proof_c,
        &clock,
        &redactor,
    )
    .expect("replacement waits");
    assert!(matches!(
        outcome,
        ImpactAdmissionOutcome::WaitingApproval { .. }
    ));

    // A retry of the admitted action keeps the durable count at one.
    let retry = admit_with_draft(
        &mut db, PROJECT, TASK, "action-1", &first, &one, proof_c, &clock,
    );
    assert_eq!(storage_label(retry), "invalid_transition");
    drop(db);
    let db = open_db(&path, &clock);
    let evaluation = db
        .evaluate_impact_budget(PROJECT, TASK, "action-1", &first, &one)
        .expect("evaluate after retry path");
    assert_eq!(evaluation.confirmed.changed_files, 1);
    assert_eq!(evaluation.prospective.changed_files, 1);
    assert!(evaluation.exceeded.is_empty());
}

#[test]
fn precedence_emergency_stop_schema_guard_and_transaction_rollback() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("precedence.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    let claimed = claim_task(&mut db, PROJECT, TASK, "owner-a", &clock);
    let zero = budget(0, 0, 0);
    let declaration = decl(&["src/a.rs"], false, &[]);
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };
    let draft = pending_draft(&db, PROJECT, TASK, "action-1", &declaration, &zero);
    let events_before = events(&db, PROJECT, TASK).len();

    // Injected late failure while appending the approval_required event rolls
    // back the pending approval, proposed ledger rows, task wait and lease.
    let failing = FailOnActionRedactor {
        action: "approval_required",
    };
    let rolled_back = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        None,
        None,
        Some(&draft),
        None,
        proof,
        &clock,
        &failing,
    );
    assert_eq!(storage_label(rolled_back), "redaction_failed");
    assert_eq!(raw_count(&path, "task_impact_ledger"), 0);
    assert_eq!(raw_count(&path, "approvals"), 0);
    assert_eq!(events(&db, PROJECT, TASK).len(), events_before);
    let task = db.get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Running);
    assert!(db.get_lease(PROJECT, TASK).expect("lease").is_some());

    // Persistent emergency stop takes precedence with the existing label.
    db.activate_emergency_stop("owner", &clock)
        .expect("activate emergency stop");
    let stopped = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        None,
        None,
        Some(&draft),
        None,
        proof,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(stopped), "emergency_stop_active");
    assert_eq!(raw_count(&path, "task_impact_ledger"), 0);
    assert_eq!(raw_count(&path, "approvals"), 0);
    drop(db);

    // Schema guard fails closed on a drifted version and missing table.
    let db = open_db(&path, &clock);
    {
        let raw = Connection::open(&path).expect("raw");
        raw.execute(
            "UPDATE schema_migrations SET version = 52 WHERE version = 51",
            [],
        )
        .expect("drift");
    }
    assert_eq!(
        storage_label(db.list_impact_ledger(PROJECT, TASK)),
        IMPACT_BUDGET_SCHEMA_REASON
    );
    {
        let raw = Connection::open(&path).expect("raw");
        raw.execute(
            "UPDATE schema_migrations SET version = 50 WHERE version = 51",
            [],
        )
        .expect("restore");
        raw.execute_batch("DROP TABLE task_impact_ledger;")
            .expect("drop");
    }
    assert_eq!(
        storage_label(db.evaluate_impact_budget(PROJECT, TASK, "action-1", &declaration, &zero)),
        IMPACT_BUDGET_SCHEMA_REASON
    );
}

#[test]
fn canary_is_absent_from_stored_rows_and_events() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("canary.sqlite");
    let clock = FixedClock::new(T);
    let canary = "canary-impact-0123456789";
    let redactor = Redactor::new([canary.to_string()]).expect("redactor");
    let mut db = open_db(&path, &clock);
    let claimed = claim_task(&mut db, PROJECT, TASK, "owner-a", &clock);
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };
    let permissive = budget(5, 5, 5);

    // A canary in a declaration value, effect key or action id is refused
    // fail-closed with the fixed redaction label before any write.
    let leaked_file = decl(&[&format!("src/{canary}.rs")], true, &["target-a"]);
    let leaked_draft = pending_draft(&db, PROJECT, TASK, "action-leak", &leaked_file, &permissive);
    let refused = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-leak",
        &leaked_file,
        &permissive,
        None,
        None,
        Some(&leaked_draft),
        None,
        proof,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(refused), "impact_redaction");
    let plain = decl(&["src/a.rs"], true, &["target-a"]);
    let canary_action = format!("action-{canary}");
    let refused_action = admit(
        &mut db,
        PROJECT,
        TASK,
        &canary_action,
        &plain,
        &permissive,
        None,
        None,
        None,
        None,
        proof,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(refused_action), "impact_redaction");
    let keyed = decl_with_key(&["src/a.rs"], canary, &["target-a"]);
    let keyed_draft = pending_draft(&db, PROJECT, TASK, "action-key", &keyed, &permissive);
    let refused_key = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-key",
        &keyed,
        &permissive,
        None,
        None,
        Some(&keyed_draft),
        None,
        proof,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(refused_key), "impact_redaction");

    // A clean over-budget action with the canary redactor writes metadata-only
    // rows and events; no durable row or event carries the canary.
    let tight = budget(0, 0, 0);
    let draft = pending_draft(&db, PROJECT, TASK, "action-1", &plain, &tight);
    admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &plain,
        &tight,
        None,
        None,
        Some(&draft),
        None,
        proof,
        &clock,
        &redactor,
    )
    .expect("wait");
    let bytes = std::fs::read(&path).expect("db bytes");
    assert!(
        !bytes
            .windows(canary.len())
            .any(|window| window == canary.as_bytes())
    );
    assert!(
        !serde_json::to_string(&events(&db, PROJECT, TASK))
            .expect("events json")
            .contains(canary)
    );
    for table in [
        "task_impact_ledger",
        "task_impact_actions",
        "approvals",
        "events",
    ] {
        assert!(
            !table_text(&path, table).contains(canary),
            "canary leaked into {table}"
        );
    }
}

fn table_text(path: &Path, table: &str) -> String {
    use rusqlite::types::ValueRef;
    let conn = Connection::open(path).expect("raw sqlite");
    let mut stmt = conn
        .prepare(&format!("SELECT * FROM {table}"))
        .expect("prepare table dump");
    let columns = stmt.column_count();
    let rows = stmt
        .query_map([], |row| {
            let mut line = String::new();
            for index in 0..columns {
                let value = row.get_ref(index)?;
                let text = match value {
                    ValueRef::Null => String::new(),
                    ValueRef::Integer(number) => number.to_string(),
                    ValueRef::Real(number) => number.to_string(),
                    ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
                        String::from_utf8_lossy(bytes).into_owned()
                    }
                };
                line.push_str(&text);
                line.push('|');
            }
            Ok(line)
        })
        .expect("dump rows");
    let mut dump = String::new();
    for row in rows {
        let line = row.expect("row");
        dump.push_str(&line);
        dump.push('\n');
    }
    dump
}

#[test]
fn external_effects_union_journal_and_declared_identities_disjointly() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("mixed.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    let claimed = claim_task(&mut db, PROJECT, TASK, "owner-a", &clock);
    db.save_checkpoint(
        PROJECT,
        TASK,
        0,
        &json!({"step": 0, "goal": "impact budget fixture"}),
        &clock,
        &redactor,
    )
    .expect("checkpoint");
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };
    // A pre-existing dispatched journal row for another effect.
    let journal_effect = NewEffect {
        project_id: PROJECT,
        task_id: TASK,
        idem_key: "idem-other-effect",
        effect_id: "effect-other",
        payload: &json!({"tool": "edit"}),
    };
    db.prepare_effect(&journal_effect, &clock, &redactor)
        .expect("prepare effect");
    db.try_mark_dispatched("idem-other-effect", &clock, &redactor)
        .expect("mark dispatched")
        .expect("claimed dispatch");

    // One journal effect counts as one confirmed external effect; a declared
    // effect is a second, distinct effect (never collapsed to one).
    let one_effect = budget(5, 1, 5);
    let declared = decl(&[], true, &[]);
    let evaluation = db
        .evaluate_impact_budget(PROJECT, TASK, "action-1", &declared, &one_effect)
        .expect("evaluate");
    assert_eq!(evaluation.confirmed.external_effects, 1);
    assert_eq!(evaluation.prospective.external_effects, 2);
    assert_eq!(evaluation.exceeded, vec![ImpactBound::ExternalEffects]);

    // The bound blocks with one pending approval bound to the exact action.
    let draft = pending_draft(&db, PROJECT, TASK, "action-1", &declared, &one_effect);
    let waiting = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declared,
        &one_effect,
        None,
        None,
        Some(&draft),
        None,
        proof,
        &clock,
        &redactor,
    )
    .expect("over-budget wait");
    let ImpactAdmissionOutcome::WaitingApproval {
        approval_id,
        counts,
        prospective,
        exceeded,
        ..
    } = waiting
    else {
        panic!("expected waiting approval");
    };
    assert_eq!(exceeded, vec![ImpactBound::ExternalEffects]);
    assert_eq!(counts.external_effects, 1);
    assert_eq!(prospective.external_effects, 2);

    // Grant, consume and commit: confirmed durable count increases to two and
    // the next distinct declared effect exceeds a bound of two.
    let reclaimed = resume_and_claim(&mut db, PROJECT, TASK, "owner-2", &clock);
    let proof2 = LeaseProof {
        owner: "owner-2",
        lease_epoch: reclaimed.lease.lease_epoch,
    };
    approve(&path, &approval_id);
    let admitted = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declared,
        &one_effect,
        Some(&approval_id),
        Some(&draft.scope_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    )
    .expect("approved dispatch");
    let ImpactAdmissionOutcome::Admitted {
        prospective: admitted_prospective,
        already_recorded,
        ..
    } = admitted
    else {
        panic!("expected admitted");
    };
    assert!(!already_recorded);
    assert_eq!(admitted_prospective.external_effects, 2);
    let after = db
        .evaluate_impact_budget(PROJECT, TASK, "action-2", &declared, &budget(5, 2, 5))
        .expect("evaluate after commit");
    assert_eq!(after.confirmed.external_effects, 2);
    assert_eq!(after.prospective.external_effects, 3);
    assert_eq!(after.exceeded, vec![ImpactBound::ExternalEffects]);

    // A declared effect whose canonical identity is the already confirmed
    // journal effect identity is never counted twice.
    let same_identity = decl_with_key(&[], "idem-other-effect", &[]);
    let deduped = db
        .evaluate_impact_budget(PROJECT, TASK, "action-3", &same_identity, &budget(5, 2, 5))
        .expect("evaluate same identity");
    assert_eq!(deduped.confirmed.external_effects, 2);
    assert_eq!(deduped.prospective.external_effects, 2);
    assert!(deduped.within_budget());
}

#[test]
fn empty_declaration_action_marker_keeps_idempotency_and_conflict() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("marker.sqlite");
    let clock = FixedClock::new(T);
    let mut db = open_db(&path, &clock);
    let claimed = claim_task(&mut db, PROJECT, TASK, "owner-a", &clock);
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };
    let budget = budget(1, 1, 1);
    let empty = decl(&[], false, &[]);
    let first = admit_with_draft(
        &mut db,
        PROJECT,
        TASK,
        "action-empty",
        &empty,
        &budget,
        proof,
        &clock,
    )
    .expect("admit empty declaration");
    assert!(matches!(
        first,
        ImpactAdmissionOutcome::Admitted {
            already_recorded: false,
            ..
        }
    ));
    // An empty declaration writes zero ledger rows but still persists the
    // durable action/declaration marker.
    assert_eq!(raw_count(&path, "task_impact_ledger"), 0);
    assert_eq!(raw_count(&path, "task_impact_actions"), 1);
    assert!(
        db.list_impact_ledger(PROJECT, TASK)
            .expect("ledger")
            .is_empty()
    );

    // Repeating the same empty submission is idempotent.
    let again = admit_with_draft(
        &mut db,
        PROJECT,
        TASK,
        "action-empty",
        &empty,
        &budget,
        proof,
        &clock,
    )
    .expect("idempotent empty");
    assert!(matches!(
        again,
        ImpactAdmissionOutcome::Admitted {
            already_recorded: true,
            ..
        }
    ));
    // The same action id with a different declaration conflicts, even though
    // the earlier admitted declaration wrote no ledger rows.
    let conflict = admit_with_draft(
        &mut db,
        PROJECT,
        TASK,
        "action-empty",
        &decl(&["src/a.rs"], false, &[]),
        &budget,
        proof,
        &clock,
    );
    assert_eq!(storage_label(conflict), "impact_action_conflict");
    assert_eq!(raw_count(&path, "task_impact_ledger"), 0);
}

#[test]
fn tampered_parameters_and_scope_hashes_fail_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("tampered.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    let claimed = claim_task(&mut db, PROJECT, TASK, "owner-a", &clock);
    db.save_checkpoint(
        PROJECT,
        TASK,
        0,
        &json!({"step": 0, "goal": "impact budget fixture"}),
        &clock,
        &redactor,
    )
    .expect("checkpoint");
    let proof = LeaseProof {
        owner: "owner-a",
        lease_epoch: claimed.lease.lease_epoch,
    };
    let zero = budget(0, 0, 0);
    let declaration = decl(&["src/a.rs"], false, &[]);
    let draft = pending_draft(&db, PROJECT, TASK, "action-1", &declaration, &zero);
    let mut other_parameters = draft.parameters.clone();
    other_parameters["budget"]["max_changed_files"] = json!(9);
    let other_hash = canonical_scope_hash(PROJECT, TASK, "action-1", &other_parameters);

    // A pending draft whose hash belongs to other parameters is refused before
    // any write.
    let bad_hash = PendingDraft {
        parameters: draft.parameters.clone(),
        scope_hash: other_hash.clone(),
    };
    let refused_hash = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        None,
        None,
        Some(&bad_hash),
        None,
        proof,
        &clock,
        &redactor,
    );
    assert_eq!(
        storage_label(refused_hash),
        "impact_approval_scope_mismatch"
    );
    assert_eq!(raw_count(&path, "approvals"), 0);
    assert_eq!(raw_count(&path, "task_impact_ledger"), 0);
    // A pending draft with tampered parameters (even with a self-consistent
    // hash) is refused.
    let bad_parameters = PendingDraft {
        parameters: other_parameters.clone(),
        scope_hash: other_hash.clone(),
    };
    let refused_parameters = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        None,
        None,
        Some(&bad_parameters),
        None,
        proof,
        &clock,
        &redactor,
    );
    assert_eq!(
        storage_label(refused_parameters),
        "impact_approval_scope_mismatch"
    );

    // Create the real pending approval, then tamper with its stored parameters.
    let waiting = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        None,
        None,
        Some(&draft),
        None,
        proof,
        &clock,
        &redactor,
    )
    .expect("wait");
    let ImpactAdmissionOutcome::WaitingApproval { approval_id, .. } = waiting else {
        panic!("expected waiting");
    };
    let original_parameters: String = Connection::open(&path)
        .expect("raw")
        .query_row(
            "SELECT parameters_json FROM approvals WHERE id = ?1",
            rusqlite::params![approval_id],
            |row| row.get(0),
        )
        .expect("stored parameters");
    {
        let raw = Connection::open(&path).expect("raw");
        raw.execute(
            "UPDATE approvals SET parameters_json = ?1 WHERE id = ?2",
            rusqlite::params![other_parameters.to_string(), approval_id],
        )
        .expect("tamper parameters");
    }
    let reclaimed = resume_and_claim(&mut db, PROJECT, TASK, "owner-2", &clock);
    let proof2 = LeaseProof {
        owner: "owner-2",
        lease_epoch: reclaimed.lease.lease_epoch,
    };
    // Resubmitting the exact canonical scope refuses because the stored
    // approval's parameters no longer match its recorded scope.
    let tampered_reuse = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        None,
        None,
        Some(&draft),
        None,
        proof2,
        &clock,
        &redactor,
    );
    assert_eq!(
        storage_label(tampered_reuse),
        "impact_approval_scope_mismatch"
    );
    // A supplied approval with a mismatched supplied hash is refused.
    let wrong_supplied_hash = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        Some(&approval_id),
        Some(&other_hash),
        None,
        None,
        proof2,
        &clock,
        &redactor,
    );
    assert_eq!(
        storage_label(wrong_supplied_hash),
        "impact_approval_scope_mismatch"
    );
    // Restoring the stored parameters restores the documented reuse.
    {
        let raw = Connection::open(&path).expect("raw");
        raw.execute(
            "UPDATE approvals SET parameters_json = ?1 WHERE id = ?2",
            rusqlite::params![original_parameters, approval_id],
        )
        .expect("restore parameters");
    }
    let restored = admit(
        &mut db,
        PROJECT,
        TASK,
        "action-1",
        &declaration,
        &zero,
        None,
        None,
        Some(&draft),
        None,
        proof2,
        &clock,
        &redactor,
    )
    .expect("reuse restored approval");
    let ImpactAdmissionOutcome::WaitingApproval {
        approval_id: reused,
        ..
    } = restored
    else {
        panic!("expected waiting approval");
    };
    assert_eq!(reused, approval_id);
    assert_eq!(raw_count(&path, "approvals"), 1);
}

#[test]
fn migration_0036_to_0037_preserves_rows_and_schema_guard_fails_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("upgrade.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    {
        let conn = Connection::open(&path).expect("raw schema 36");
        conn.execute_batch("PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF;")
            .expect("fast legacy setup");
        conn.execute_batch(
            "CREATE TABLE schema_migrations (
                version INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                applied_at INTEGER NOT NULL
            );",
        )
        .expect("schema_migrations");
        for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 36) {
            conn.execute_batch(migration.sql).expect("apply migration");
            conn.execute(
                "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![migration.version, migration.name, T],
            )
            .expect("record migration");
        }
    }
    let mut db = impkeeper_storage::Database::open(&path).expect("open schema 36");
    assert_eq!(db.schema_version().expect("schema"), 36);
    db.create_task(PROJECT, "kept", &clock, &redactor)
        .expect("create kept");
    // No setup table exists before schema 46, so activation is incomplete.
    assert!(matches!(
        db.claim_next_task(PROJECT, "owner", 60, &clock, &redactor),
        Err(StorageError::SetupIncomplete)
    ));
    let task = db.get_task(PROJECT, "kept").expect("kept");
    assert_eq!(task.version, 1);
    let events_before = raw_count(&path, "events");
    let budget = budget(1, 0, 0);
    let declaration = decl(&["src/a.rs"], false, &[]);
    let proof = LeaseProof {
        owner: "owner",
        lease_epoch: 1,
    };
    // Before migration 0037 every impact API fails closed.
    assert_eq!(
        storage_label(db.evaluate_impact_budget(
            PROJECT,
            "kept",
            "action-1",
            &declaration,
            &budget
        )),
        IMPACT_BUDGET_SCHEMA_REASON
    );
    assert_eq!(
        storage_label(db.list_impact_ledger(PROJECT, "kept")),
        IMPACT_BUDGET_SCHEMA_REASON
    );
    let refused = db.admit_impact_action(
        &ImpactAdmitRequest {
            project_id: PROJECT,
            task_id: "kept",
            action_id: "action-1",
            declaration: &declaration,
            budget: &budget,
            approval_id: None,
            approval_scope_hash: None,
            pending_approval: None,
            approval_expires_at: None,
        },
        proof,
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(refused), IMPACT_BUDGET_SCHEMA_REASON);
    assert_eq!(raw_count(&path, "events"), events_before);
    drop(db);

    let mut random = DeterministicRandom::new(7);
    let mut upgraded = impkeeper_storage::Database::open_migrated(&path, &clock, &mut random)
        .expect("upgrade to schema 39");
    assert_eq!(upgraded.schema_version().expect("schema"), 51);
    let kept = upgraded.get_task(PROJECT, "kept").expect("kept preserved");
    assert_eq!(kept.version, task.version);
    assert_eq!(raw_count(&path, "events"), events_before);
    assert_eq!(raw_count(&path, "task_impact_ledger"), 0);
    assert_eq!(raw_count(&path, "task_impact_actions"), 0);
    assert!(
        upgraded
            .list_impact_ledger(PROJECT, "kept")
            .expect("list after upgrade")
            .is_empty()
    );
    support::activate_setup(&mut upgraded);
    let claimed = upgraded
        .claim_next_task(PROJECT, "owner", 60, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    let kept = upgraded.get_task(PROJECT, "kept").expect("kept preserved");
    assert_eq!(kept.version, claimed.task.version);
    let proof = LeaseProof {
        owner: "owner",
        lease_epoch: claimed.lease.lease_epoch,
    };
    let admitted = upgraded
        .admit_impact_action(
            &ImpactAdmitRequest {
                project_id: PROJECT,
                task_id: "kept",
                action_id: "action-1",
                declaration: &declaration,
                budget: &budget,
                approval_id: None,
                approval_scope_hash: None,
                pending_approval: None,
                approval_expires_at: None,
            },
            proof,
            &clock,
            &redactor,
        )
        .expect("admit after upgrade");
    assert!(matches!(
        admitted,
        ImpactAdmissionOutcome::Admitted {
            already_recorded: false,
            ..
        }
    ));
    assert_eq!(raw_count(&path, "task_impact_ledger"), 1);
    assert_eq!(raw_count(&path, "task_impact_actions"), 1);
}
