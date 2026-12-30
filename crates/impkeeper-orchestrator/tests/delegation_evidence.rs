use std::collections::HashMap;
mod support;
use std::num::NonZeroU32;
use std::path::Path;
use std::time::Instant;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_core::task::{ResumePolicy, WaitReason};
use impkeeper_orchestrator::delegation::*;
use impkeeper_orchestrator::{
    CheckpointDraft, LinkedCheckpointRequest, Orchestrator, OrchestratorError, TaskAuthorityRefs,
    TaskRevalidation,
};
use impkeeper_security::policy::RiskTier;
use impkeeper_storage::{
    CheckpointEvidenceRequest, ClaimedTask, Database, DelegationFence, DelegationJoin,
    DelegationState, MAX_CHECKPOINT_DELEGATION_LINKS, MIGRATIONS, ReadBackMode,
    SqliteEffectReceiver, StorageError, WaitRequest,
};
use rusqlite::{Connection, params};
use serde_json::json;

const CANARY: &str = "fixture-worker-reference-canary-wp05";
const PROJECT: &str = "project";
const TASK: &str = "task";

fn budget(tokens: u64, seconds: u32) -> Budget {
    Budget {
        tokens,
        seconds,
        micros_eur: 0,
    }
}

fn claim(db: &mut Database, project: &str, task: &str, clock: &FixedClock) -> ClaimedTask {
    let redactor = Redactor::empty();
    db.create_task(project, task, clock, &redactor).unwrap();
    let claim = db
        .claim_next_task(project, "worker", 30, clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, task);
    claim
}

fn open(path: &Path, clock: &FixedClock) -> Orchestrator {
    let mut orch = Orchestrator::open(path, clock, &mut DeterministicRandom::new(1)).unwrap();
    support::activate_orchestrator(&mut orch);
    orch
}

fn host_id(n: u32) -> NonZeroU32 {
    NonZeroU32::new(n).unwrap()
}

fn retained(db: &mut Database, claim: &ClaimedTask, slot: &str, clock: &FixedClock) {
    let fence = DelegationFence::from_claim(claim).unwrap();
    db.start_delegation(fence, slot, false, clock).unwrap();
    db.settle_verified_delegation(fence, slot, &[host_id(42)], clock)
        .unwrap();
}

#[test]
fn invalid_and_stale_runtime_claims_leave_no_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("evidence.sqlite");
    let clock = FixedClock::new(100);
    let mut orch = open(&path, &clock);
    let claim = claim(orch.database_mut(), PROJECT, TASK, &clock);
    let pool = DelegationPool::new(&Instant::now);
    let scope = pool.root(budget(100, 60)).unwrap();
    let assignment = Assignment {
        specialist: "reviewer".into(),
        objective: "test".into(),
        scope: "fixture".into(),
        model_policy: "fixture-model".into(),
        tool_policy: "read-only".into(),
        criteria: vec!["tests".into(), "audit".into()],
        inputs: vec![],
        dependencies: vec![],
        required: false,
        expensive: false,
        risk: RiskTier::R2Modify,
        budget: budget(10, 10),
    };
    let authority = DelegationAuthority {
        stores: None,
        refs: TaskAuthorityRefs::default(),
    };
    let fence = DelegationFence::from_claim(&claim).unwrap();
    let run = |orch: &mut Orchestrator, slot: &str, make: &dyn Fn(AssignmentId) -> Claim| {
        scope.run_durable(
            orch.database_mut(),
            DurableAssignment {
                fence,
                slot,
                assignment: &assignment,
                authority: &authority,
            },
            &clock,
            |id, _, _, _| make(id),
            |_, _, receipt| match (slot, receipt.criterion.as_str(), receipt.reference.as_str()) {
                ("refused", "audit", CANARY) => None,
                ("stale", "audit", CANARY) => {
                    clock.advance(30);
                    Some(host_id(2))
                }
                ("refused" | "stale", "tests", CANARY) => Some(host_id(1)),
                _ => panic!("verifier must not see an invalid claim"),
            },
        )
    };
    let evidence = |id| {
        vec![
            Receipt {
                assignment: id,
                criterion: "tests".into(),
                reference: CANARY.into(),
            },
            Receipt {
                assignment: id,
                criterion: "audit".into(),
                reference: CANARY.into(),
            },
        ]
    };
    let mut previous_assignment = None;
    for slot in [
        "failed",
        "missing",
        "wrong-criterion",
        "wrong-assignment",
        "refused",
        "stale",
    ] {
        let result = run(&mut orch, slot, &|id| match slot {
            "failed" => Claim::Failed,
            "missing" => Claim::Succeeded { evidence: vec![] },
            "wrong-criterion" => {
                let mut evidence = evidence(id);
                evidence[1].criterion = "unassigned".into();
                Claim::Succeeded { evidence }
            }
            "wrong-assignment" => {
                let mut evidence = evidence(id);
                evidence[1].assignment = previous_assignment.unwrap();
                Claim::Succeeded { evidence }
            }
            _ => Claim::Succeeded {
                evidence: evidence(id),
            },
        });
        if slot == "missing" {
            // Construct a real, unrelated process-local ID through the pool.
            scope
                .run(
                    &assignment,
                    |id, _, _| {
                        previous_assignment = Some(id);
                        Claim::Failed
                    },
                    |_, _, _| false,
                )
                .unwrap();
        }
        let expected = if slot == "stale" {
            assert!(matches!(
                result,
                Err(DurableError::Storage(StorageError::LeaseExpired { .. }))
            ));
            DelegationState::Started
        } else {
            assert!(matches!(result, Ok(Resolution::OptionalFailed)));
            DelegationState::OptionalFailed
        };
        assert_eq!(
            orch.database()
                .get_delegation(PROJECT, TASK, slot)
                .unwrap()
                .unwrap()
                .state,
            expected
        );
        assert!(
            orch.list_delegation_receipts(PROJECT, TASK, slot)
                .unwrap()
                .is_empty()
        );
    }
    let raw = Connection::open(path).unwrap();
    assert_eq!(
        raw.query_row("SELECT count(*) FROM delegation_receipts", [], |r| r
            .get::<_, u32>(0))
            .unwrap(),
        0
    );
}

#[test]
fn late_sqlite_failure_rolls_back_slot_and_partial_receipt_set() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("evidence.sqlite");
    let clock = FixedClock::new(100);
    let mut orch = open(&path, &clock);
    let claim = claim(orch.database_mut(), PROJECT, TASK, &clock);
    let db = orch.database_mut();
    let fence = DelegationFence::from_claim(&claim).unwrap();
    db.start_delegation(fence, "slot", true, &clock).unwrap();
    for ids in [
        vec![],
        vec![host_id(1); impkeeper_core::MAX_DELEGATION_RECEIPTS + 1],
    ] {
        assert!(
            matches!(db.settle_verified_delegation(fence, "slot", &ids, &clock), Err(StorageError::InvalidInput(r)) if r == "delegation_evidence_count")
        );
    }
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER reject_second_receipt BEFORE INSERT ON delegation_receipts
         WHEN NEW.criterion_index = 1
         BEGIN
             SELECT CASE WHEN (SELECT count(*) FROM delegation_receipts) = 1
                          AND (SELECT state FROM task_delegations WHERE slot = NEW.slot) = 'verified'
                         THEN RAISE(ABORT, 'late receipt refusal') ELSE RAISE(ABORT, 'fixture not late') END;
         END;",
    ).unwrap();
    let ids = [host_id(1), host_id(u32::MAX)];
    assert!(
        matches!(db.settle_verified_delegation(fence, "slot", &ids, &clock),
        Err(StorageError::Sqlite(rusqlite::Error::SqliteFailure(_, Some(message)))) if message == "late receipt refusal")
    );
    let reopened = Database::open(&path).unwrap();
    let slot = reopened
        .get_delegation(PROJECT, TASK, "slot")
        .unwrap()
        .unwrap();
    assert_eq!(
        (slot.state, slot.finished_at),
        (DelegationState::Started, None)
    );
    assert_eq!(
        raw.query_row("SELECT count(*) FROM delegation_receipts", [], |r| r
            .get::<_, u32>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        reopened.get_task(PROJECT, TASK).unwrap().version,
        claim.task.version
    );
    raw.execute_batch("DROP TRIGGER reject_second_receipt")
        .unwrap();
    db.settle_verified_delegation(fence, "slot", &ids, &clock)
        .unwrap();
    assert!(
        reopened
            .list_delegation_receipts(PROJECT, TASK, "slot")
            .unwrap()
            .iter()
            .map(|r| r.evidence_id)
            .eq(ids)
    );
}

#[test]
fn checkpoint_links_are_atomic_scoped_exact_historical_and_not_authority() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("evidence.sqlite");
    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut orch = open(&path, &clock);
    let main = claim(orch.database_mut(), PROJECT, TASK, &clock);
    let other_task = claim(orch.database_mut(), PROJECT, "other-task", &clock);
    let other_project = claim(orch.database_mut(), "other-project", "third-task", &clock);
    let db = orch.database_mut();
    let fence = DelegationFence::from_claim(&main).unwrap();
    retained(db, &main, "alpha", &clock);
    retained(db, &main, "omega", &clock);
    retained(db, &other_task, "other-task-only", &clock);
    retained(db, &other_project, "other-project-only", &clock);
    for (slot, state) in [
        ("state-only", DelegationState::Verified),
        ("failed", DelegationState::OptionalFailed),
    ] {
        db.start_delegation(fence, slot, false, &clock).unwrap();
        db.settle_delegation(fence, slot, state, &clock).unwrap();
    }

    let initial = orch
        .checkpoint(
            PROJECT,
            TASK,
            &CheckpointDraft::minimal(1, "setup", "review"),
            &clock,
            &redactor,
        )
        .unwrap();
    let version = orch.database().get_task(PROJECT, TASK).unwrap().version;
    let draft = CheckpointDraft::minimal(2, "reviewed fixture", "confirm");
    let attach = |orch: &mut Orchestrator, project, expected_task_version, slots: &[&str]| {
        orch.checkpoint_with_evidence(
            LinkedCheckpointRequest {
                project_id: project,
                task_id: TASK,
                expected_task_version,
                draft: &draft,
                slots,
            },
            &clock,
            &redactor,
        )
    };
    let raw = Connection::open(&path).unwrap();
    let snapshot = || {
        raw.query_row(
            "SELECT version, step,
            (SELECT count(*) FROM events WHERE task_id = ?1),
            (SELECT count(*) FROM checkpoint_history WHERE task_id = ?1),
            (SELECT count(*) FROM checkpoint_delegation_links WHERE task_id = ?1),
            (SELECT state_json FROM checkpoints WHERE task_id = ?1)
         FROM tasks WHERE task_id = ?1",
            [TASK],
            |r| {
                Ok((
                    r.get::<_, u32>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, u32>(2)?,
                    r.get::<_, u32>(3)?,
                    r.get::<_, u32>(4)?,
                    r.get::<_, String>(5)?,
                ))
            },
        )
        .unwrap()
    };
    let before = snapshot();
    for rejected_slot in [
        "state-only",
        "failed",
        "missing",
        "other-task-only",
        "other-project-only",
    ] {
        let err = attach(&mut orch, PROJECT, version, &["alpha", rejected_slot]).unwrap_err();
        assert!(
            matches!(err, impkeeper_orchestrator::OrchestratorError::Storage(StorageError::InvalidInput(reason)) if reason == "checkpoint_link_unverified")
        );
    }
    let invalid_reason = |err: OrchestratorError| match err {
        OrchestratorError::Storage(StorageError::InvalidInput(reason)) => reason,
        other => panic!("unexpected error: {other:?}"),
    };
    assert_eq!(
        invalid_reason(attach(&mut orch, PROJECT, version, &[]).unwrap_err()),
        "checkpoint_link_count"
    );
    assert_eq!(
        invalid_reason(
            attach(
                &mut orch,
                PROJECT,
                version,
                &vec!["alpha"; MAX_CHECKPOINT_DELEGATION_LINKS + 1]
            )
            .unwrap_err()
        ),
        "checkpoint_link_count"
    );
    assert_eq!(
        invalid_reason(attach(&mut orch, PROJECT, version, &["alpha", "alpha"]).unwrap_err()),
        "checkpoint_link_duplicate"
    );
    assert_eq!(
        attach(&mut orch, "other-project", version, &["alpha"])
            .unwrap_err()
            .label(),
        "project_mismatch"
    );
    assert_eq!(
        attach(&mut orch, PROJECT, main.task.version, &["alpha"])
            .unwrap_err()
            .label(),
        "version_conflict"
    );
    assert_eq!(
        orch.list_delegation_receipts("other-project", TASK, "alpha")
            .unwrap_err()
            .label(),
        "project_mismatch"
    );
    assert_eq!(
        orch.list_delegation_receipts(PROJECT, TASK, "other-task-only")
            .unwrap_err()
            .label(),
        "delegation_not_found"
    );
    assert_eq!(snapshot(), before);

    raw.execute_batch(&format!(
        "CREATE TRIGGER reject_second_link BEFORE INSERT ON checkpoint_delegation_links
         WHEN NEW.slot = 'omega'
         BEGIN
             SELECT CASE WHEN (SELECT count(*) FROM checkpoint_delegation_links WHERE task_id = NEW.task_id) = 1
                          AND (SELECT version FROM tasks WHERE task_id = NEW.task_id) = {}
                          AND (SELECT count(*) FROM checkpoint_history WHERE task_id = NEW.task_id) = {}
                          AND (SELECT count(*) FROM events WHERE task_id = NEW.task_id) = {}
                         THEN RAISE(ABORT, 'late checkpoint refusal') ELSE RAISE(ABORT, 'fixture not late') END;
         END;", before.0 + 1, before.3 + 1, before.2 + 1,
    )).unwrap();
    let error = attach(&mut orch, PROJECT, version, &["alpha", "omega"]).unwrap_err();
    assert!(
        matches!(error, impkeeper_orchestrator::OrchestratorError::Storage(
        StorageError::Sqlite(rusqlite::Error::SqliteFailure(_, Some(message)))) if message == "late checkpoint refusal")
    );
    assert_eq!(snapshot(), before);
    assert_eq!(
        orch.read_checkpoint_with_evidence(PROJECT, TASK, initial.version + 1)
            .unwrap(),
        None
    );
    raw.execute_batch("DROP TRIGGER reject_second_link")
        .unwrap();

    let committed = attach(&mut orch, PROJECT, version, &["omega", "alpha"]).unwrap();
    assert_eq!(committed.version, initial.version + 1);
    assert_eq!(
        orch.database().get_task(PROJECT, TASK).unwrap().version,
        version + 1
    );
    let latest = orch
        .checkpoint(
            PROJECT,
            TASK,
            &CheckpointDraft::minimal(3, "generic", "confirm"),
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(latest.version, committed.version + 1);
    assert!(!committed.state.to_string().contains("alpha"));
    assert!(!committed.state.to_string().contains("omega"));
    drop(orch);
    let mut orch = open(&path, &clock);
    let exact = orch
        .read_checkpoint_with_evidence(PROJECT, TASK, committed.version)
        .unwrap()
        .unwrap();
    assert_eq!(exact.checkpoint, committed);
    assert!(
        exact
            .links
            .iter()
            .map(|l| l.slot.as_str())
            .eq(["alpha", "omega"])
    );
    assert!(
        exact
            .links
            .iter()
            .all(|l| l.attempt == main.attempt.attempt_number)
    );
    assert!(
        orch.read_checkpoint_with_evidence(PROJECT, TASK, latest.version)
            .unwrap()
            .unwrap()
            .links
            .is_empty()
    );
    assert_eq!(
        orch.read_checkpoint_with_evidence(PROJECT, "other-task", committed.version)
            .unwrap(),
        None
    );
    assert_eq!(
        orch.read_checkpoint_with_evidence("other-project", TASK, committed.version)
            .unwrap_err()
            .label(),
        "project_mismatch"
    );

    let fresh_version = orch.database().get_task(PROJECT, TASK).unwrap().version;
    orch.database_mut()
        .mark_waiting(
            &WaitRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_version: fresh_version,
                reason: WaitReason::Approval,
                resume_policy: ResumePolicy::Auto,
                next_eligible_at: Some(100),
            },
            &clock,
            &redactor,
        )
        .unwrap();
    let mut receiver = SqliteEffectReceiver::open(
        dir.path().join("receiver.sqlite"),
        ReadBackMode::Authoritative,
    )
    .unwrap();
    let report = orch
        .recover(
            PROJECT,
            &mut receiver,
            &HashMap::from([(TASK.into(), TaskRevalidation::all_clear())]),
            None,
            &clock,
            &redactor,
        )
        .unwrap();
    assert!(
        report
            .blocked
            .iter()
            .any(|b| b.task_id == TASK && b.reason == "authority_missing")
    );
    assert!(!report.resumed.iter().any(|r| r.task_id == TASK));
    assert_eq!(
        orch.read_checkpoint_with_evidence(PROJECT, TASK, committed.version)
            .unwrap(),
        Some(exact)
    );
}

struct FailingRedactor {
    calls: std::sync::atomic::AtomicUsize,
}

impl FailingRedactor {
    fn new() -> Self {
        Self {
            calls: std::sync::atomic::AtomicUsize::new(0),
        }
    }
}

impl PayloadRedactor for FailingRedactor {
    // Succeed on the checkpoint state so the task update is written, then fail
    // on the event payload to exercise rollback of an already-written row.
    fn redact(&self, value: &serde_json::Value) -> Result<serde_json::Value, RedactionError> {
        if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            Ok(value.clone())
        } else {
            Err(RedactionError::Failed)
        }
    }
}

#[test]
fn linked_checkpoint_redaction_failure_rolls_back_task_history_event_and_links() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("evidence.sqlite");
    let clock = FixedClock::new(100);
    let mut orch = open(&path, &clock);
    let main = claim(orch.database_mut(), PROJECT, TASK, &clock);
    retained(orch.database_mut(), &main, "alpha", &clock);
    let raw = Connection::open(&path).unwrap();
    let snapshot = || {
        raw.query_row(
            "SELECT version,
                    (SELECT count(*) FROM events WHERE task_id = ?1),
                    (SELECT count(*) FROM checkpoint_history WHERE task_id = ?1),
                    (SELECT count(*) FROM checkpoints WHERE task_id = ?1),
                    (SELECT count(*) FROM checkpoint_delegation_links WHERE task_id = ?1)
             FROM tasks WHERE task_id = ?1",
            [TASK],
            |row| {
                Ok((
                    row.get::<_, u32>(0)?,
                    row.get::<_, u32>(1)?,
                    row.get::<_, u32>(2)?,
                    row.get::<_, u32>(3)?,
                    row.get::<_, u32>(4)?,
                ))
            },
        )
        .unwrap()
    };
    let before = snapshot();
    let draft = CheckpointDraft::minimal(1, "reviewed fixture", "confirm");
    let failed = orch
        .checkpoint_with_evidence(
            LinkedCheckpointRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: main.task.version,
                draft: &draft,
                slots: &["alpha"],
            },
            &clock,
            &FailingRedactor::new(),
        )
        .unwrap_err();
    assert!(matches!(
        failed,
        OrchestratorError::Storage(StorageError::Redaction(_))
    ));
    assert_eq!(snapshot(), before);
    assert!(
        orch.read_checkpoint_with_evidence(PROJECT, TASK, 1)
            .unwrap()
            .is_none()
    );
    let committed = orch
        .checkpoint_with_evidence(
            LinkedCheckpointRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: main.task.version,
                draft: &draft,
                slots: &["alpha"],
            },
            &clock,
            &Redactor::empty(),
        )
        .unwrap();
    assert_eq!(committed.version, 1);
    assert_eq!(
        orch.read_checkpoint_with_evidence(PROJECT, TASK, committed.version)
            .unwrap()
            .unwrap()
            .links
            .len(),
        1
    );
}

#[test]
fn schema_seven_upgrade_preserves_started_and_verified_without_backfilling_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.sqlite");
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch("CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)").unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 7) {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            params![migration.version, migration.name],
        )
        .unwrap();
    }
    drop(raw);
    let clock = FixedClock::new(100);
    let mut db = Database::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), 7);
    let claim = support::legacy_claim(
        &mut db,
        &path,
        (PROJECT, TASK),
        "worker",
        30,
        &clock,
        &Redactor::empty(),
    );
    let fence = DelegationFence::from_claim(&claim).unwrap();
    for slot in ["legacy-started", "legacy-verified", "legacy-reconciled"] {
        db.start_delegation(fence, slot, slot == "legacy-verified", &clock)
            .unwrap();
    }
    db.settle_delegation(fence, "legacy-verified", DelegationState::Verified, &clock)
        .unwrap();
    db.save_checkpoint(
        PROJECT,
        TASK,
        1,
        &json!({"legacy": true}),
        &clock,
        &Redactor::empty(),
    )
    .unwrap();
    clock.advance(30);
    db.reconcile_delegation(
        PROJECT,
        TASK,
        "legacy-reconciled",
        DelegationState::Verified,
        &clock,
    )
    .unwrap();
    let before = db.list_delegations(PROJECT, TASK, &clock).unwrap();
    assert!(before.iter().any(|s| s.slot == "legacy-started"
        && s.state == DelegationState::Started
        && s.interrupted));
    let legacy_version = db.get_task(PROJECT, TASK).unwrap().version;
    let schema_refusals = [
        db.list_delegation_receipts(PROJECT, TASK, "legacy-verified")
            .unwrap_err(),
        db.save_checkpoint_with_evidence(
            CheckpointEvidenceRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: legacy_version,
                step: 2,
                state: &json!({}),
                slots: &["legacy-verified"],
            },
            &clock,
            &Redactor::empty(),
        )
        .unwrap_err(),
        db.checkpoint_with_evidence(PROJECT, TASK, 1).unwrap_err(),
        db.settle_verified_delegation(fence, "legacy-started", &[host_id(1)], &clock)
            .unwrap_err(),
    ];
    for error in schema_refusals {
        assert!(
            matches!(error, StorageError::InvalidInput(r) if r == "delegation_evidence_schema")
        );
    }
    assert_eq!(
        db.get_delegation(PROJECT, TASK, "legacy-started")
            .unwrap()
            .unwrap()
            .state,
        DelegationState::Started
    );
    let applied = db.migrate(&clock).unwrap();
    assert_eq!(applied.len(), 44);
    assert_eq!(applied[0].name, "0008_delegation_evidence");
    assert_eq!(applied[1].name, "0009_competing_writes");
    assert_eq!(applied[2].name, "0010_loop_detection");
    assert_eq!(applied[3].name, "0011_triggers_scheduler");
    assert_eq!(applied[4].name, "0012_emergency_stop");
    assert_eq!(applied[5].name, "0013_session_handover");
    assert_eq!(applied[6].name, "0014_eta");
    assert_eq!(applied[7].name, "0015_quota_failover");
    assert_eq!(applied[8].name, "0016_route_scope_policy");
    assert_eq!(applied[9].name, "0017_route_health_clock");
    assert_eq!(applied[10].name, "0018_context_engine");
    assert_eq!(applied[11].name, "0019_context_profiles");
    assert_eq!(applied[12].name, "0020_context_inspector_cache");
    assert_eq!(applied[13].name, "0021_project_knowledge");
    assert_eq!(applied[14].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[15].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[16].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[17].name, "0025_knowledge_telemetry");
    assert_eq!(applied[18].name, "0026_extensions");
    assert_eq!(applied[20].name, "0028_extension_workers");
    assert_eq!(applied[21].version, 29);
    assert_eq!(applied[21].name, "0029_extension_hooks_workflows");
    drop(db);
    let mut db = Database::open(&path).unwrap();
    assert_eq!(db.list_delegations(PROJECT, TASK, &clock).unwrap(), before);
    assert_eq!(
        db.delegation_join(PROJECT, TASK, &clock).unwrap(),
        DelegationJoin::Clear
    );
    assert_eq!(db.get_task(PROJECT, TASK).unwrap().version, legacy_version);
    let legacy_checkpoint = db
        .checkpoint_with_evidence(PROJECT, TASK, 1)
        .unwrap()
        .unwrap();
    assert!(legacy_checkpoint.links.is_empty());
    assert_eq!(
        (
            legacy_checkpoint.checkpoint.step,
            legacy_checkpoint.checkpoint.state.clone()
        ),
        (1, json!({"legacy": true}))
    );
    for slot in before {
        assert!(
            db.list_delegation_receipts(PROJECT, TASK, &slot.slot)
                .unwrap()
                .is_empty()
        );
        assert!(
            matches!(db.save_checkpoint_with_evidence(CheckpointEvidenceRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: legacy_version,
                step: 2,
                state: &json!({}),
                slots: &[&slot.slot],
            }, &clock, &Redactor::empty()), Err(StorageError::InvalidInput(r)) if r == "checkpoint_link_unverified")
        );
    }
}
