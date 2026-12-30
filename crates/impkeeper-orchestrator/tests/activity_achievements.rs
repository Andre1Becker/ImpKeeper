use std::num::NonZeroU32;
mod support;
use std::path::Path;

use impkeeper_core::EVENT_SCHEMA_VERSION;
use impkeeper_core::activity_achievements::{
    AchievementKind, ApprovalDecision, InspectTargetKind, OwnerInteraction,
};
use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::TaskStatus;
use impkeeper_storage::{
    ClaimedTask, Database, DelegationFence, FinishOutcome, LeaseProof, ReplayOutcome, SteerUpdate,
    StorageError,
};
use rusqlite::params;
use serde_json::{Value, json};

fn open(path: &Path, clock: &FixedClock) -> Database {
    let mut db =
        Database::open_migrated(path, clock, &mut DeterministicRandom::new(7)).expect("database");
    support::activate_database(&mut db);
    db
}

fn empty() -> Redactor {
    Redactor::empty()
}

fn label(error: StorageError) -> &'static str {
    match error {
        StorageError::Activity(label) => label,
        other => panic!("expected activity error, got {other:?}"),
    }
}

fn claim(
    db: &mut Database,
    project: &str,
    owner: &str,
    clock: &FixedClock,
    redactor: &Redactor,
) -> ClaimedTask {
    db.claim_next_task(project, owner, 600, clock, redactor)
        .expect("claim")
        .expect("queued task")
}

fn proof<'a>(claim: &'a ClaimedTask) -> LeaseProof<'a> {
    LeaseProof {
        owner: &claim.lease.owner,
        lease_epoch: claim.lease.lease_epoch,
    }
}

fn finish_completed(
    db: &mut Database,
    project: &str,
    task: &str,
    claim: &ClaimedTask,
    clock: &FixedClock,
    redactor: &Redactor,
) {
    let version = db.get_task(project, task).expect("task").version;
    let finished = db
        .finish_task(
            project,
            task,
            version,
            proof(claim),
            FinishOutcome::Completed,
            clock,
            redactor,
        )
        .expect("finish");
    assert_eq!(finished.status, TaskStatus::Completed);
}

fn finish_failed(
    db: &mut Database,
    project: &str,
    task: &str,
    claim: &ClaimedTask,
    clock: &FixedClock,
    redactor: &Redactor,
) {
    let version = db.get_task(project, task).expect("task").version;
    db.finish_task(
        project,
        task,
        version,
        proof(claim),
        FinishOutcome::Failed { reason: "boom" },
        clock,
        redactor,
    )
    .expect("finish failed");
}

fn insert_raw_event(
    path: &Path,
    project: &str,
    task: &str,
    event_type: &str,
    payload: Value,
    version: u32,
    at: i64,
) {
    let conn = rusqlite::Connection::open(path).expect("raw connection");
    conn.execute(
        "INSERT INTO events
            (project_id, task_id, type, payload_json, state_version, created_at, schema_version)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            project,
            task,
            event_type,
            payload.to_string(),
            i64::from(version),
            at,
            i64::from(EVENT_SCHEMA_VERSION)
        ],
    )
    .expect("insert raw event");
}

fn raw_count(path: &Path, table: &str) -> i64 {
    let conn = rusqlite::Connection::open(path).expect("raw connection");
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .expect("count")
}

fn raw_scan_absent(path: &Path, needle: &[u8]) {
    let bytes = std::fs::read(path).expect("db bytes");
    assert!(
        !bytes.windows(needle.len()).any(|window| window == needle),
        "canary found in database"
    );
    let wal = path.with_extension("sqlite-wal");
    if let Ok(wal_bytes) = std::fs::read(&wal) {
        assert!(
            !wal_bytes
                .windows(needle.len())
                .any(|window| window == needle),
            "canary found in WAL"
        );
    }
}

#[test]
fn schema_30_refuses_every_new_api_and_upgrade_preserves_rows_without_backfill() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let clock = FixedClock::new(1_000);
    let redactor = empty();
    let mut db = open(&path, &clock);
    assert_eq!(db.schema_version().unwrap(), 51);
    assert!(db.has_activity_achievements_schema().unwrap());
    db.create_task("project-a", "kept", &clock, &redactor)
        .unwrap();
    db.record_owner_interaction(
        "owner-1",
        OwnerInteraction::WorkspaceClosed,
        &clock,
        &redactor,
    )
    .unwrap();
    assert_eq!(raw_count(&path, "app_events"), 1);

    // Simulate a schema-30 database by dropping the three tables, every
    // later migration's tables and the migration rows while keeping the WP01
    // task/event rows.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "DROP TABLE stagnation_stops;
             DROP TABLE drift_findings;
             DROP TABLE progress_reports;
             DROP TABLE checkpoint_attempts;
             DROP TABLE task_goal_contracts;
             DROP TABLE achievement_notice_state;
             DROP TABLE achievement_unlocks;
             DROP TABLE app_events;
             DROP TABLE approvals;
             DROP TABLE telemetry_retention_policies;
             DROP TABLE telemetry_retention_schedules;
             DROP TABLE resource_leases;
             DROP TABLE task_impact_ledger;
             DROP TABLE task_impact_actions;
         DROP TABLE task_forks;
         DROP TABLE result_candidates;
         DROP TABLE result_conflicts;
         DROP TABLE context_compression_signals;
         DROP TABLE context_compression_saturations;
         DROP TABLE task_file_changes;
         DROP TABLE setup_steps;
         DROP TABLE setup_record;
         DROP TABLE projects;
         DROP TABLE agent_profiles;
         DROP TABLE autonomy_overrides;
         DROP TABLE provider_disclosure_profiles;
         DROP TABLE conversation_proposals;
         DROP TABLE conversation_tasks;
         DROP TABLE conversation_events;
         DROP TABLE conversation_turns;
         DROP TABLE conversations;
             ALTER TABLE quota_snapshots DROP COLUMN window_label;
             DELETE FROM schema_migrations WHERE version IN (31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51);",
        )
        .unwrap();
    }
    assert_eq!(db.schema_version().unwrap(), 30);
    assert!(!db.has_activity_achievements_schema().unwrap());

    let interaction = OwnerInteraction::WorkspaceOpened;
    assert_eq!(
        label(
            db.record_owner_interaction("owner-1", interaction, &clock, &redactor)
                .unwrap_err()
        ),
        "activity_achievements_schema"
    );
    assert_eq!(
        label(
            db.record_restart_recovery("owner-1", "project-a", "kept", &clock, &redactor)
                .unwrap_err()
        ),
        "activity_achievements_schema"
    );
    assert_eq!(
        label(db.evaluate_achievements("owner-1", &clock).unwrap_err()),
        "activity_achievements_schema"
    );
    assert_eq!(
        label(db.achievement_page("owner-1").unwrap_err()),
        "activity_achievements_schema"
    );
    assert_eq!(
        label(
            db.mark_achievement_notices_seen("owner-1", 0, &clock)
                .unwrap_err()
        ),
        "activity_achievements_schema"
    );
    assert_eq!(
        label(db.list_app_events("owner-1", 0, 10).unwrap_err()),
        "activity_achievements_schema"
    );

    let applied = db.migrate(&clock).unwrap();
    assert_eq!(applied.len(), 21);
    assert_eq!(applied[0].version, 31);
    assert_eq!(applied[0].name, "0031_activity_achievements");
    assert_eq!(applied[1].version, 32);
    assert_eq!(applied[1].name, "0032_drift_stagnation");
    assert_eq!(applied[2].version, 33);
    assert_eq!(applied[2].name, "0033_approval_store");
    assert_eq!(applied[3].version, 34);
    assert_eq!(applied[3].name, "0034_plan_quota_window_label");
    assert_eq!(applied[4].version, 35);
    assert_eq!(applied[4].name, "0035_telemetry_retention");
    assert_eq!(applied[5].version, 36);
    assert_eq!(applied[5].name, "0036_resource_leases");
    assert_eq!(applied[6].version, 37);
    assert_eq!(applied[6].name, "0037_task_impact_budget");
    assert_eq!(applied[7].version, 38);
    assert_eq!(applied[7].name, "0038_task_forks");
    assert_eq!(applied[8].version, 39);
    assert_eq!(applied[8].name, "0039_result_conflicts");
    assert_eq!(applied[9].name, "0040_compression_signals");
    assert_eq!(applied[10].name, "0041_task_file_changes");
    assert_eq!(db.schema_version().unwrap(), 51);
    assert!(db.has_activity_achievements_schema().unwrap());
    // Existing rows survive; no app event, unlock or notice row is backfilled.
    assert_eq!(db.get_task("project-a", "kept").unwrap().task_id, "kept");
    match db.replay("project-a", "kept", None).unwrap() {
        ReplayOutcome::Events(page) => assert_eq!(page.events.len(), 1),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
    assert_eq!(raw_count(&path, "app_events"), 0);
    assert_eq!(raw_count(&path, "achievement_unlocks"), 0);
    assert_eq!(raw_count(&path, "achievement_notice_state"), 0);
    let page = db.achievement_page("owner-1").unwrap();
    assert_eq!(page.total_count, 17);
    assert_eq!(page.unlocked_count, 0);
    assert!(
        db.activity_office_projection("project-a")
            .unwrap()
            .desks
            .len()
            == 4
    );
}

#[test]
fn partial_and_drifted_schema_fail_closed_and_missing_trigger_is_detected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let clock = FixedClock::new(1_000);
    let db = open(&path, &clock);
    assert!(db.has_activity_achievements_schema().unwrap());

    // Drop one append-only trigger: the schema gate must fail closed.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("DROP TRIGGER app_events_no_delete;")
            .unwrap();
    }
    assert_eq!(
        label(db.has_activity_achievements_schema().unwrap_err()),
        "activity_achievements_schema"
    );
    assert_eq!(
        label(db.achievement_page("owner-1").unwrap_err()),
        "activity_achievements_schema"
    );
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER app_events_no_delete
             BEFORE DELETE ON app_events
             BEGIN
                 SELECT RAISE(ABORT, 'app_events_append_only');
             END;",
        )
        .unwrap();
    }
    assert!(db.has_activity_achievements_schema().unwrap());

    // Drop one table: partial schema fails closed as schema error, not false.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("DROP TABLE achievement_notice_state;")
            .unwrap();
    }
    assert_eq!(
        label(db.has_activity_achievements_schema().unwrap_err()),
        "activity_achievements_schema"
    );

    // Secondary connection drop of a column (drifted schema) also fails.
    let dir2 = tempfile::tempdir().unwrap();
    let path2 = dir2.path().join("db.sqlite");
    let db2 = open(&path2, &clock);
    {
        let conn = rusqlite::Connection::open(&path2).unwrap();
        conn.execute_batch(
            "DROP TABLE achievement_notice_state;
             CREATE TABLE achievement_notice_state (
                 profile_id TEXT PRIMARY KEY,
                 seen_through_seq INTEGER NOT NULL
             ) STRICT;",
        )
        .unwrap();
    }
    assert_eq!(
        label(db2.has_activity_achievements_schema().unwrap_err()),
        "activity_achievements_schema"
    );
}

#[test]
fn owner_interaction_redaction_fails_closed_and_canary_stays_out_of_storage() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let clock = FixedClock::new(1_000);
    let canary = "CANARY_ACTIVITY_TOKEN";
    let redactor = Redactor::new([canary]).unwrap();
    let mut db = open(&path, &clock);

    assert_eq!(
        label(
            db.record_owner_interaction(
                "owner-1",
                OwnerInteraction::OpenFinishedTaskDetails {
                    task_id: canary.to_string(),
                },
                &clock,
                &redactor,
            )
            .unwrap_err()
        ),
        "activity_redaction"
    );
    assert_eq!(
        label(
            db.record_owner_interaction(
                canary,
                OwnerInteraction::WorkspaceClosed,
                &clock,
                &redactor,
            )
            .unwrap_err()
        ),
        "activity_redaction"
    );
    assert_eq!(raw_count(&path, "app_events"), 0);
    raw_scan_absent(&path, canary.as_bytes());

    // A redactor for an unrelated secret accepts clean identities.
    let unrelated = Redactor::new(["OTHER_SECRET_VALUE"]).unwrap();
    let recorded = db
        .record_owner_interaction(
            "owner-1",
            OwnerInteraction::InspectItem {
                target_kind: InspectTargetKind::Agent,
                target_id: "agent-1".to_string(),
            },
            &clock,
            &unrelated,
        )
        .unwrap();
    assert_eq!(recorded.seq, 1);
    assert_eq!(recorded.event_type.as_str(), "owner_interaction_recorded");
    raw_scan_absent(&path, canary.as_bytes());

    // Identity and payload labels fail closed.
    assert_eq!(
        label(
            db.record_owner_interaction(
                "bad profile",
                OwnerInteraction::WorkspaceClosed,
                &clock,
                &empty(),
            )
            .unwrap_err()
        ),
        "activity_identity"
    );
    assert_eq!(
        label(
            db.record_owner_interaction(
                "owner-1",
                OwnerInteraction::ReplayActivityStream {
                    from_seq: 5,
                    latest_seq: 5,
                },
                &clock,
                &empty(),
            )
            .unwrap_err()
        ),
        "activity_payload"
    );
    assert_eq!(
        label(
            db.record_restart_recovery("owner-1", "bad project", "task-1", &clock, &empty())
                .unwrap_err()
        ),
        "activity_identity"
    );
    // Restart-recovery payload and profile identity are redaction-checked
    // fail-closed before any write.
    assert_eq!(
        label(
            db.record_restart_recovery("owner-1", canary, "task-1", &clock, &redactor)
                .unwrap_err()
        ),
        "activity_redaction"
    );
    assert_eq!(
        label(
            db.record_restart_recovery(canary, "project-a", "task-1", &clock, &redactor)
                .unwrap_err()
        ),
        "activity_redaction"
    );
    assert_eq!(raw_count(&path, "app_events"), 1);
    raw_scan_absent(&path, canary.as_bytes());
}

#[test]
fn app_events_replay_pages_without_gaps_and_notice_mark_is_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let clock = FixedClock::new(1_000);
    let mut db = open(&path, &clock);
    let kinds = [
        OwnerInteraction::WorkspaceClosed,
        OwnerInteraction::WorkspaceOpened,
        OwnerInteraction::OpenFinishedTaskDetails {
            task_id: "task-1".to_string(),
        },
        OwnerInteraction::InspectItem {
            target_kind: InspectTargetKind::Task,
            target_id: "task-1".to_string(),
        },
        OwnerInteraction::OpenApprovalDetails {
            approval_id: "approval-1".to_string(),
        },
        OwnerInteraction::ApprovalDecisionRecorded {
            approval_id: "approval-1".to_string(),
            decision: ApprovalDecision::Approved,
        },
        OwnerInteraction::ReplayActivityStream {
            from_seq: 1,
            latest_seq: 4,
        },
    ];
    for (index, kind) in kinds.into_iter().enumerate() {
        clock.advance(1);
        let event = db
            .record_owner_interaction("owner-1", kind, &clock, &empty())
            .unwrap();
        assert_eq!(event.seq, i64::try_from(index + 1).unwrap());
    }
    let mut replayed = Vec::new();
    let mut after = 0;
    loop {
        let page = db.list_app_events("owner-1", after, 3).unwrap();
        if page.is_empty() {
            break;
        }
        for event in &page {
            assert!(event.seq > after || replayed.is_empty() || event.seq > *after_of(&replayed));
            replayed.push(event.seq);
            after = event.seq;
        }
        assert!(page.len() <= 3);
    }
    assert_eq!(replayed, vec![1, 2, 3, 4, 5, 6, 7]);
    // Another profile has its own empty stream.
    assert!(db.list_app_events("owner-2", 0, 10).unwrap().is_empty());
    assert_eq!(
        label(db.list_app_events("owner-1", -1, 10).unwrap_err()),
        "activity_payload"
    );
    assert_eq!(
        label(db.list_app_events("owner-1", 0, 0).unwrap_err()),
        "activity_payload"
    );
    assert_eq!(
        label(db.list_app_events("owner-1", 0, 257).unwrap_err()),
        "activity_payload"
    );

    // Notice mark: scope bounded by the latest profile app event sequence and
    // monotonic.
    assert_eq!(
        label(
            db.mark_achievement_notices_seen("owner-1", 8, &clock)
                .unwrap_err()
        ),
        "achievement_notice_scope"
    );
    assert_eq!(
        label(
            db.mark_achievement_notices_seen("owner-1", -1, &clock)
                .unwrap_err()
        ),
        "achievement_notice_scope"
    );
    let state = db
        .mark_achievement_notices_seen("owner-1", 5, &clock)
        .unwrap();
    assert_eq!(state.seen_through_seq, 5);
    assert_eq!(
        label(
            db.mark_achievement_notices_seen("owner-1", 4, &clock)
                .unwrap_err()
        ),
        "achievement_notice_state"
    );
    // Equal advance is allowed; the refused backwards call changed nothing.
    let state = db
        .mark_achievement_notices_seen("owner-1", 5, &clock)
        .unwrap();
    assert_eq!(state.seen_through_seq, 5);
    assert_eq!(raw_count(&path, "achievement_notice_state"), 1);
}

fn after_of(events: &[i64]) -> &i64 {
    events.last().expect("non-empty")
}

#[test]
fn all_goals_unlock_profile_wide_persist_across_reopen_and_stay_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let clock = FixedClock::new(5_000);
    let redactor = empty();
    let mut db = open(&path, &clock);

    // Empty page: hidden goals masked, visible progress bounded at zero.
    let page = db.achievement_page("owner-1").unwrap();
    assert_eq!(page.unlocked_count, 0);
    assert_eq!(page.unseen_count, 0);
    assert_eq!(
        page.goals
            .iter()
            .filter(|goal| goal.kind == AchievementKind::Hidden)
            .count(),
        6
    );
    for goal in &page.goals {
        if goal.kind == AchievementKind::Hidden {
            assert_eq!(goal.name, "???");
            assert_eq!(goal.id, None);
            assert_eq!(goal.progress, None);
        }
    }
    assert_eq!(
        page.goals
            .iter()
            .find(|goal| goal.id.as_deref() == Some("steady-hands"))
            .unwrap()
            .progress
            .as_ref()
            .unwrap()
            .current,
        0
    );

    // Workspace closed before the first verified completion: night-shift.
    db.record_owner_interaction(
        "owner-1",
        OwnerInteraction::WorkspaceClosed,
        &clock,
        &redactor,
    )
    .unwrap();

    // 1. task-a: verified completion with uncertain/reconciled effect, cost
    // evidence, session-rotation and failover handovers.
    db.create_task("project-a", "task-a", &clock, &redactor)
        .unwrap();
    clock.advance(1);
    let claim_a = claim(&mut db, "project-a", "worker-a", &clock, &redactor);
    let version_a = db.get_task("project-a", "task-a").unwrap().version;
    insert_raw_event(
        &path,
        "project-a",
        "task-a",
        "effect_uncertain",
        json!({ "idem_key": "effect-1", "effect_id": "e1" }),
        version_a,
        clock.now_unix_seconds(),
    );
    clock.advance(1);
    insert_raw_event(
        &path,
        "project-a",
        "task-a",
        "effect_reconciled",
        json!({ "idem_key": "effect-1", "effect_id": "e1" }),
        version_a,
        clock.now_unix_seconds(),
    );
    clock.advance(1);
    insert_raw_event(
        &path,
        "project-a",
        "task-a",
        "cost_evidence_recorded",
        json!({ "cost_label": "measured", "cost_micros": 7 }),
        version_a,
        clock.now_unix_seconds(),
    );
    clock.advance(1);
    insert_raw_event(
        &path,
        "project-a",
        "task-a",
        "task_handover_recorded",
        json!({ "kind": "session_rotation" }),
        version_a,
        clock.now_unix_seconds(),
    );
    clock.advance(1);
    insert_raw_event(
        &path,
        "project-a",
        "task-a",
        "task_handover_recorded",
        json!({
            "kind": "failover",
            "source_provider": "p1",
            "source_model": "m1",
            "target_provider": "p2",
            "target_model": "m2",
        }),
        version_a,
        clock.now_unix_seconds(),
    );
    clock.advance(1);
    finish_completed(&mut db, "project-a", "task-a", &claim_a, &clock, &redactor);

    // 2. task-h: three attempts ending in verified completion.
    db.create_task("project-a", "task-h", &clock, &redactor)
        .unwrap();
    clock.advance(1);
    for attempt in 0..2 {
        let claimed = claim(&mut db, "project-a", "worker-h", &clock, &redactor);
        assert_eq!(claimed.attempt.attempt_number, attempt + 1);
        clock.advance(1);
        finish_failed(&mut db, "project-a", "task-h", &claimed, &clock, &redactor);
        let version = db.get_task("project-a", "task-h").unwrap().version;
        db.retry_task("project-a", "task-h", version, None, &clock, &redactor)
            .unwrap();
        clock.advance(1);
    }
    let claim_h = claim(&mut db, "project-a", "worker-h", &clock, &redactor);
    clock.advance(1);
    finish_completed(&mut db, "project-a", "task-h", &claim_h, &clock, &redactor);

    // 3. task-d: steering while running followed by verified completion.
    db.create_task("project-a", "task-d", &clock, &redactor)
        .unwrap();
    clock.advance(1);
    let claim_d = claim(&mut db, "project-a", "worker-d", &clock, &redactor);
    let version_d = db.get_task("project-a", "task-d").unwrap().version;
    db.steer_task(
        "project-a",
        "task-d",
        version_d,
        &SteerUpdate {
            from_step: 0,
            invalidated_steps: Vec::new(),
            invalidated_approvals: Vec::new(),
            note: Some("steer note CANARY_OFFICE_TEXT".to_string()),
        },
        &clock,
        &redactor,
    )
    .unwrap();
    clock.advance(1);
    finish_completed(&mut db, "project-a", "task-d", &claim_d, &clock, &redactor);

    // 4. task-r: checkpoint, restart recovery, verified completion.
    db.create_task("project-a", "task-r", &clock, &redactor)
        .unwrap();
    clock.advance(1);
    let claim_r = claim(&mut db, "project-a", "worker-r", &clock, &redactor);
    db.save_checkpoint(
        "project-a",
        "task-r",
        1,
        &json!({ "step": 1 }),
        &clock,
        &redactor,
    )
    .unwrap();
    clock.advance(1);
    db.record_restart_recovery("owner-1", "project-a", "task-r", &clock, &redactor)
        .unwrap();
    clock.advance(1);
    finish_completed(&mut db, "project-a", "task-r", &claim_r, &clock, &redactor);

    // 5. task-t: delegated slot with retained verified receipt.
    db.create_task("project-a", "task-t", &clock, &redactor)
        .unwrap();
    clock.advance(1);
    let claim_t = claim(&mut db, "project-a", "worker-t", &clock, &redactor);
    db.start_delegation(
        DelegationFence::from_claim(&claim_t).unwrap(),
        "slot-verified",
        true,
        &clock,
    )
    .unwrap();
    clock.advance(1);
    db.settle_verified_delegation(
        DelegationFence::from_claim(&claim_t).unwrap(),
        "slot-verified",
        &[NonZeroU32::new(1).unwrap()],
        &clock,
    )
    .unwrap();
    clock.advance(1);
    finish_completed(&mut db, "project-a", "task-t", &claim_t, &clock, &redactor);

    // 6. Five more completions on a second project (steady-hands = ten).
    for index in 1..=5 {
        let task = format!("task-b{index}");
        db.create_task("project-b", &task, &clock, &redactor)
            .unwrap();
        clock.advance(1);
        let claimed = claim(&mut db, "project-b", "worker-b", &clock, &redactor);
        clock.advance(1);
        finish_completed(&mut db, "project-b", &task, &claimed, &clock, &redactor);
    }
    db.record_owner_interaction(
        "owner-1",
        OwnerInteraction::WorkspaceOpened,
        &clock,
        &redactor,
    )
    .unwrap();

    // 7. Four agents working at the same recorded instant: three running
    // leads plus one started shared-desk subagent.
    for task in ["lead-c1", "lead-c2", "lead-c3"] {
        db.create_task("project-c", task, &clock, &redactor)
            .unwrap();
    }
    clock.advance(1);
    let claim_c1 = claim(&mut db, "project-c", "worker-c1", &clock, &redactor);
    let _claim_c2 = claim(&mut db, "project-c", "worker-c2", &clock, &redactor);
    let _claim_c3 = claim(&mut db, "project-c", "worker-c3", &clock, &redactor);
    db.start_delegation(
        DelegationFence::from_claim(&claim_c1).unwrap(),
        "slot-shared",
        false,
        &clock,
    )
    .unwrap();
    clock.advance(1);

    // Owner interactions: receipt details, five distinct inspections,
    // approval details before decision, replay from an earlier point.
    db.record_owner_interaction(
        "owner-1",
        OwnerInteraction::OpenFinishedTaskDetails {
            task_id: "task-a".to_string(),
        },
        &clock,
        &redactor,
    )
    .unwrap();
    for (kind, id) in [
        (InspectTargetKind::Task, "task-a"),
        (InspectTargetKind::Message, "message-1"),
        (InspectTargetKind::Agent, "agent-1"),
        (InspectTargetKind::Task, "task-b1"),
        (InspectTargetKind::Message, "message-2"),
    ] {
        db.record_owner_interaction(
            "owner-1",
            OwnerInteraction::InspectItem {
                target_kind: kind,
                target_id: id.to_string(),
            },
            &clock,
            &redactor,
        )
        .unwrap();
    }
    db.record_owner_interaction(
        "owner-1",
        OwnerInteraction::OpenApprovalDetails {
            approval_id: "approval-1".to_string(),
        },
        &clock,
        &redactor,
    )
    .unwrap();
    db.record_owner_interaction(
        "owner-1",
        OwnerInteraction::ApprovalDecisionRecorded {
            approval_id: "approval-1".to_string(),
            decision: ApprovalDecision::Approved,
        },
        &clock,
        &redactor,
    )
    .unwrap();
    db.record_owner_interaction(
        "owner-1",
        OwnerInteraction::ReplayActivityStream {
            from_seq: 1,
            latest_seq: 5,
        },
        &clock,
        &redactor,
    )
    .unwrap();

    // Emergency stop activated and later released.
    let report = db.activate_emergency_stop("owner-1", &clock).unwrap();
    clock.advance(1);
    db.release_emergency_stop("owner-1", report.state.version, &[], &clock)
        .unwrap();

    let events_before = raw_count(&path, "events");
    let tasks_before = raw_count(&path, "tasks");
    let app_events_before_evaluate = raw_count(&path, "app_events");
    assert_eq!(app_events_before_evaluate, 12);
    let page = db.evaluate_achievements("owner-1", &clock).unwrap();
    assert_eq!(page.total_count, 17);
    assert_eq!(page.unlocked_count, 17);
    assert_eq!(page.unseen_count, 17);
    for goal in &page.goals {
        assert!(goal.unlocked, "goal {} not unlocked", goal.slot);
        assert!(goal.unlocked_at.is_some());
        assert!(goal.notice_seq.is_some());
    }
    let steady = page
        .goals
        .iter()
        .find(|goal| goal.id.as_deref() == Some("steady-hands"))
        .unwrap();
    assert_eq!(steady.progress.as_ref().unwrap().current, 10);
    let four = page
        .goals
        .iter()
        .find(|goal| goal.id.as_deref() == Some("four-desks"))
        .unwrap();
    assert_eq!(four.progress.as_ref().unwrap().current, 4);
    let red_button = page
        .goals
        .iter()
        .find(|goal| goal.id.as_deref() == Some("red-button"))
        .unwrap();
    assert_eq!(red_button.name, "Red Button");
    assert_eq!(red_button.slot, "hidden_4");
    // Evaluation writes unlocks and one unlock event per goal only; it never
    // changes tasks or project events.
    assert_eq!(raw_count(&path, "events"), events_before);
    assert_eq!(raw_count(&path, "tasks"), tasks_before);
    assert_eq!(raw_count(&path, "achievement_unlocks"), 17);
    assert_eq!(
        raw_count(&path, "app_events"),
        app_events_before_evaluate + 17
    );
    let timestamps: Vec<i64> = page
        .goals
        .iter()
        .map(|goal| goal.unlocked_at.unwrap())
        .collect();
    let app_events_before = raw_count(&path, "app_events");

    // Re-evaluation and page reads are idempotent and read-only.
    clock.advance(100);
    let again = db.evaluate_achievements("owner-1", &clock).unwrap();
    assert_eq!(again.unlocked_count, 17);
    assert_eq!(raw_count(&path, "app_events"), app_events_before);
    for (goal, original) in again.goals.iter().zip(&timestamps) {
        assert_eq!(goal.unlocked_at, Some(*original));
    }
    let app_events_before_page = raw_count(&path, "app_events");
    let read_page = db.achievement_page("owner-1").unwrap();
    assert_eq!(read_page.unlocked_count, 17);
    assert_eq!(raw_count(&path, "app_events"), app_events_before_page);

    // Mark notices seen: unseen count drops to zero and stays bounded.
    let latest_seq: i64 = {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.query_row(
            "SELECT MAX(seq) FROM app_events WHERE profile_id = 'owner-1'",
            [],
            |row| row.get(0),
        )
        .unwrap()
    };
    let notice = db
        .mark_achievement_notices_seen("owner-1", latest_seq, &clock)
        .unwrap();
    assert_eq!(notice.unseen_count, 0);
    assert_eq!(db.achievement_page("owner-1").unwrap().unseen_count, 0);

    // Reopen the database: unlocks, timestamps and notice state persist.
    drop(db);
    let clock = FixedClock::new(9_999);
    let mut reopened = open(&path, &clock);
    let reopened_page = reopened.achievement_page("owner-1").unwrap();
    assert_eq!(reopened_page.unlocked_count, 17);
    assert_eq!(reopened_page.unseen_count, 0);
    for (goal, original) in reopened_page.goals.iter().zip(&timestamps) {
        assert_eq!(goal.unlocked_at, Some(*original));
    }
    // A different profile shares the recorded project facts and global
    // emergency history but keeps its own unlock set and unseen notices; the
    // profile-scoped owner interactions and restart records belong to owner-1.
    let other = reopened.evaluate_achievements("owner-2", &clock).unwrap();
    assert_eq!(other.unlocked_count, 11);
    assert_eq!(other.unseen_count, 11);
    assert!(
        other
            .goals
            .iter()
            .any(|goal| goal.id.as_deref() == Some("first-light") && goal.unlocked)
    );
    assert!(
        other
            .goals
            .iter()
            .any(|goal| goal.id.as_deref() == Some("receipt-reader") && !goal.unlocked)
    );
    assert_eq!(
        reopened.achievement_page("owner-1").unwrap().unseen_count,
        0
    );
    assert_eq!(
        raw_count(&path, "achievement_unlocks"),
        17 + i64::from(other.unlocked_count)
    );
}

#[test]
fn office_projection_is_read_only_deterministic_and_project_scoped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let clock = FixedClock::new(3_000);
    let redactor = empty();
    let mut db = open(&path, &clock);
    for index in 1..=5 {
        db.create_task("office-a", &format!("task-{index}"), &clock, &redactor)
            .unwrap();
    }
    db.create_task("office-b", "other-task", &clock, &redactor)
        .unwrap();
    clock.advance(1);
    let claim_1 = claim(&mut db, "office-a", "worker-a", &clock, &redactor);
    let claim_2 = claim(&mut db, "office-a", "worker-a", &clock, &redactor);
    clock.advance(1);
    db.start_delegation(
        DelegationFence::from_claim(&claim_2).unwrap(),
        "slot-open",
        true,
        &clock,
    )
    .unwrap();
    clock.advance(1);
    db.start_delegation(
        DelegationFence::from_claim(&claim_2).unwrap(),
        "slot-done",
        false,
        &clock,
    )
    .unwrap();
    db.settle_verified_delegation(
        DelegationFence::from_claim(&claim_2).unwrap(),
        "slot-done",
        &[NonZeroU32::new(1).unwrap()],
        &clock,
    )
    .unwrap();
    let version = db.get_task("office-a", "task-1").unwrap().version;
    db.steer_task(
        "office-a",
        "task-1",
        version,
        &SteerUpdate {
            from_step: 0,
            invalidated_steps: Vec::new(),
            invalidated_approvals: Vec::new(),
            note: Some("CANARY_OFFICE_TEXT".to_string()),
        },
        &clock,
        &redactor,
    )
    .unwrap();
    clock.advance(1);

    let events_before = raw_count(&path, "events");
    let tasks_before = raw_count(&path, "tasks");
    let first = db.activity_office_projection("office-a").unwrap();
    let second = db.activity_office_projection("office-a").unwrap();
    assert_eq!(first, second);
    assert_eq!(first.floor.project_id, "office-a");
    assert_eq!(first.desks.len(), 4);
    assert_eq!(first.shared_desk.seats.len(), 2);
    assert_eq!(first.waiting_count, 1);
    assert!(first.workers.iter().all(|worker| worker.laptop));
    assert!(first.ambient.plant_motion && first.ambient.window_motion);
    let serialized = serde_json::to_string(&first).unwrap();
    assert!(!serialized.contains("other-task"));
    assert!(!serialized.contains("CANARY_OFFICE_TEXT"));
    // One verified receipt slot produced a delivery fact; the open shared
    // seat hosts one subagent.
    assert_eq!(first.deliveries.len(), 1);
    assert_eq!(first.deliveries[0].slot, "slot-done");
    assert_eq!(first.deliveries[0].receipts, 1);
    assert_eq!(
        first
            .shared_desk
            .seats
            .iter()
            .filter(|seat| seat.occupant.is_some())
            .count(),
        1
    );

    finish_completed(&mut db, "office-a", "task-1", &claim_1, &clock, &redactor);
    clock.advance(1);
    let after_finish = db.activity_office_projection("office-a").unwrap();
    assert_eq!(after_finish.waiting_count, 0);
    assert_eq!(after_finish.desks.len(), 4);
    assert_eq!(after_finish.whiteboard.completed_task_ids, vec!["task-1"]);
    let events_after = raw_count(&path, "events");
    let tasks_after = raw_count(&path, "tasks");
    assert!(events_after > events_before);
    assert_eq!(tasks_after, tasks_before);
    // Projection itself wrote nothing: repeated reads do not change counts.
    let again = db.activity_office_projection("office-a").unwrap();
    assert_eq!(again, after_finish);
    assert_eq!(raw_count(&path, "events"), events_after);
    assert_eq!(raw_count(&path, "tasks"), tasks_after);

    assert_eq!(
        label(db.activity_office_projection("bad project").unwrap_err()),
        "activity_identity"
    );
}

#[test]
fn malformed_stored_app_events_fail_closed_on_every_read_path() {
    let malformed_payloads = [
        // Owner interaction with an unexpected extra key.
        json!({ "kind": "workspace_closed", "extra": true }),
        // Unknown owner interaction kind.
        json!({ "kind": "invented_kind" }),
        // Restart recovery with a missing task_id.
        json!({ "project_id": "project-a" }),
        // Achievement unlock for an unknown goal.
        json!({ "goal_id": "invented-goal", "unlocked_at": 1 }),
    ];
    for payload in malformed_payloads {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        let clock = FixedClock::new(1_000);
        let mut db = open(&path, &clock);
        let type_label = match payload.get("kind") {
            Some(_) => "owner_interaction_recorded",
            None if payload.get("project_id").is_some() => "restart_recovery_recorded",
            None => "achievement_unlocked",
        };
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute(
                "INSERT INTO app_events
                    (profile_id, type, payload_json, created_at, schema_version)
                 VALUES ('owner-1', ?1, ?2, 100, 1)",
                params![type_label, payload.to_string()],
            )
            .unwrap();
        }
        for error in [
            db.list_app_events("owner-1", 0, 10).unwrap_err(),
            db.achievement_page("owner-1").unwrap_err(),
            db.evaluate_achievements("owner-1", &clock).unwrap_err(),
        ] {
            assert_eq!(label(error), "activity_payload", "{payload}");
        }
    }
}

#[test]
fn evaluate_achievements_rolls_back_unlock_rows_and_events_on_late_failure() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let clock = FixedClock::new(1_000);
    let redactor = empty();
    let mut db = open(&path, &clock);
    db.create_task("project-a", "task-a", &clock, &redactor)
        .unwrap();
    let claimed = claim(&mut db, "project-a", "worker-a", &clock, &redactor);
    finish_completed(&mut db, "project-a", "task-a", &claimed, &clock, &redactor);
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER test_achievement_abort
             BEFORE INSERT ON app_events
             WHEN NEW.type = 'achievement_unlocked'
             BEGIN
                 SELECT RAISE(ABORT, 'forced_achievement_abort');
             END;",
        )
        .unwrap();
    }
    let error = db.evaluate_achievements("owner-1", &clock).unwrap_err();
    assert!(matches!(error, StorageError::Sqlite(_)), "{error:?}");
    assert_eq!(raw_count(&path, "achievement_unlocks"), 0);
    assert_eq!(raw_count(&path, "app_events"), 0);
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("DROP TRIGGER test_achievement_abort;")
            .unwrap();
    }
    let page = db.evaluate_achievements("owner-1", &clock).unwrap();
    assert!(page.unlocked_count >= 1);
    assert_eq!(
        raw_count(&path, "achievement_unlocks"),
        i64::from(page.unlocked_count)
    );
    assert_eq!(
        raw_count(&path, "app_events"),
        i64::from(page.unlocked_count)
    );
}

#[test]
fn office_projection_tolerates_missing_delegation_tables_and_fails_closed_on_bad_facts() {
    // Older schema without delegation tables: no subagents or receipts.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let clock = FixedClock::new(1_000);
    let redactor = empty();
    let mut db = open(&path, &clock);
    db.create_task("project-a", "task-1", &clock, &redactor)
        .unwrap();
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys = OFF;
             DROP TABLE delegation_receipts;
             DROP TABLE task_delegations;",
        )
        .unwrap();
    }
    let projection = db.activity_office_projection("project-a").unwrap();
    assert_eq!(projection.workers.len(), 1);
    assert!(projection.deliveries.is_empty());

    // Malformed stored project event fails the projection closed.
    let dir2 = tempfile::tempdir().unwrap();
    let path2 = dir2.path().join("db.sqlite");
    let mut db2 = open(&path2, &clock);
    db2.create_task("project-a", "task-1", &clock, &redactor)
        .unwrap();
    insert_raw_event(
        &path2,
        "project-a",
        "task-1",
        "task_status_changed",
        json!({ "from": "queued", "to": "invented_status" }),
        1,
        clock.now_unix_seconds(),
    );
    assert_eq!(
        label(db2.activity_office_projection("project-a").unwrap_err()),
        "activity_projection_payload"
    );

    // Malformed stored task status fails the projection closed.
    let dir3 = tempfile::tempdir().unwrap();
    let path3 = dir3.path().join("db.sqlite");
    let mut db3 = open(&path3, &clock);
    db3.create_task("project-a", "task-1", &clock, &redactor)
        .unwrap();
    {
        let conn = rusqlite::Connection::open(&path3).unwrap();
        conn.execute_batch("UPDATE tasks SET status = 'invented_status';")
            .unwrap();
    }
    assert_eq!(
        label(db3.activity_office_projection("project-a").unwrap_err()),
        "activity_projection_payload"
    );
}
