mod support;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::event::{EventType, NewEvent};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::TaskStatus;
use impkeeper_storage::{Database, NewEffect, StorageError, Transition};
use serde_json::json;

const NOW: i64 = 1_767_225_600;

fn open_unactivated_db(dir: &tempfile::TempDir) -> (Database, FixedClock, std::path::PathBuf) {
    let path = dir.path().join("claim_peek.sqlite");
    let clock = FixedClock::new(NOW);
    let mut random = DeterministicRandom::new(11);
    let db = Database::open_migrated(&path, &clock, &mut random).expect("open migrated");
    (db, clock, path)
}

fn open_db(dir: &tempfile::TempDir) -> (Database, FixedClock, std::path::PathBuf) {
    let (mut db, clock, path) = open_unactivated_db(dir);
    support::activate_setup(&mut db);
    (db, clock, path)
}

fn create(db: &mut Database, project: &str, task: &str, clock: &FixedClock) {
    let redactor = Redactor::empty();
    db.create_task(project, task, clock, &redactor)
        .expect("create task");
}

fn peek_id(db: &Database, project: &str, now: i64) -> Option<String> {
    db.peek_claimable_task(project, now)
        .expect("peek")
        .map(|task| task.task_id)
}

#[test]
fn peek_matches_claim_next_in_queue_order_and_project_scope() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    for (project, task) in [
        ("project-a", "task-1"),
        ("project-a", "task-2"),
        ("project-a", "task-3"),
        ("project-b", "task-x"),
    ] {
        create(&mut db, project, task, &clock);
    }

    // The peek returns the FIFO head without claiming, leasing or writing.
    assert_eq!(peek_id(&db, "project-a", NOW).as_deref(), Some("task-1"));
    let before = db.get_task("project-a", "task-1").expect("task");
    assert_eq!(before.status, TaskStatus::Queued);
    assert_eq!(before.version, 1);
    assert_eq!(before.lease_epoch, 0);
    assert!(
        db.get_lease("project-a", "task-1")
            .expect("lease")
            .is_none()
    );
    assert_eq!(peek_id(&db, "project-a", NOW).as_deref(), Some("task-1"));

    // Claiming selects the same task the peek reported each time.
    for expected in ["task-1", "task-2", "task-3"] {
        assert_eq!(peek_id(&db, "project-a", NOW).as_deref(), Some(expected));
        let claimed = db
            .claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
            .expect("claim")
            .expect("claimed");
        assert_eq!(claimed.task.task_id, expected);
    }
    assert_eq!(peek_id(&db, "project-a", NOW), None);
    assert!(
        db.claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
            .expect("claim")
            .is_none()
    );
    // The other project is independent.
    assert_eq!(peek_id(&db, "project-b", NOW).as_deref(), Some("task-x"));
    let claimed = db
        .claim_next_task("project-b", "worker-1", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claimed.task.task_id, "task-x");
}

#[test]
fn peek_matches_claim_next_for_due_and_future_retrying_tasks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    create(&mut db, "project-a", "task-1", &clock);
    create(&mut db, "project-a", "task-2", &clock);
    let task = db.get_task("project-a", "task-1").expect("task");
    db.retry_later(
        "project-a",
        "task-1",
        task.version,
        Some(NOW + 10),
        &clock,
        &redactor,
    )
    .expect("retry later");

    // The future retrying task is not claimable yet; the queued successor is.
    assert_eq!(peek_id(&db, "project-a", NOW).as_deref(), Some("task-2"));
    let claimed = db
        .claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claimed.task.task_id, "task-2");

    // Once due, the retrying task is the claimable head again.
    assert_eq!(
        peek_id(&db, "project-a", NOW + 10).as_deref(),
        Some("task-1")
    );
    let due = FixedClock::new(NOW + 10);
    let claimed = db
        .claim_next_task("project-a", "worker-1", 30, &due, &redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claimed.task.task_id, "task-1");
}

#[test]
fn peek_treats_a_retrying_task_without_due_time_as_claimable() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    create(&mut db, "project-a", "task-1", &clock);
    create(&mut db, "project-a", "task-2", &clock);
    let task = db.get_task("project-a", "task-1").expect("task");
    db.retry_later("project-a", "task-1", task.version, None, &clock, &redactor)
        .expect("retry later");

    assert_eq!(peek_id(&db, "project-a", NOW).as_deref(), Some("task-1"));
    let claimed = db
        .claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claimed.task.task_id, "task-1");
}

#[test]
fn peek_skips_uncertain_journal_like_claim_next() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    create(&mut db, "project-a", "task-1", &clock);
    create(&mut db, "project-a", "task-2", &clock);
    let payload = json!({"action": "uncertain"});
    db.prepare_effect(
        &NewEffect {
            project_id: "project-a",
            task_id: "task-1",
            idem_key: "idem-1",
            effect_id: "effect-1",
            payload: &payload,
        },
        &clock,
        &redactor,
    )
    .expect("prepare");
    db.mark_dispatched("idem-1", &clock, &redactor)
        .expect("dispatched");
    db.mark_effect_uncertain("idem-1", "read_back_unavailable", &clock, &redactor)
        .expect("uncertain");
    let reconciling = db.get_task("project-a", "task-1").expect("task");
    db.transition_task(
        &Transition {
            project_id: "project-a",
            task_id: "task-1",
            expected_version: reconciling.version,
            new_status: TaskStatus::Queued,
            wait_reason: None,
            step: None,
            events: vec![NewEvent::new(
                EventType::TaskStatusChanged,
                json!({"from": "reconciling", "to": "queued"}),
            )],
        },
        &clock,
        &redactor,
    )
    .expect("force queued");

    // Even a forced queued status never makes the uncertain task claimable.
    assert_eq!(peek_id(&db, "project-a", NOW).as_deref(), Some("task-2"));
    let claimed = db
        .claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claimed.task.task_id, "task-2");

    // With only the uncertain task left both calls select nothing.
    let path = dir.path().join("only_uncertain.sqlite");
    let mut random = DeterministicRandom::new(12);
    let mut only = Database::open_migrated(&path, &clock, &mut random).expect("open");
    support::activate_setup(&mut only);
    create(&mut only, "project-a", "task-1", &clock);
    let payload = json!({"action": "uncertain"});
    only.prepare_effect(
        &NewEffect {
            project_id: "project-a",
            task_id: "task-1",
            idem_key: "idem-2",
            effect_id: "effect-2",
            payload: &payload,
        },
        &clock,
        &redactor,
    )
    .expect("prepare");
    only.mark_dispatched("idem-2", &clock, &redactor)
        .expect("dispatched");
    only.mark_effect_uncertain("idem-2", "read_back_unavailable", &clock, &redactor)
        .expect("uncertain");
    let reconciling = only.get_task("project-a", "task-1").expect("task");
    only.transition_task(
        &Transition {
            project_id: "project-a",
            task_id: "task-1",
            expected_version: reconciling.version,
            new_status: TaskStatus::Queued,
            wait_reason: None,
            step: None,
            events: vec![NewEvent::new(
                EventType::TaskStatusChanged,
                json!({"from": "reconciling", "to": "queued"}),
            )],
        },
        &clock,
        &redactor,
    )
    .expect("force queued");
    assert_eq!(peek_id(&only, "project-a", NOW), None);
    assert!(
        only.claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
            .expect("claim")
            .is_none()
    );
}

#[test]
fn peek_applies_conflict_delegation_and_stagnation_guards_by_seed() {
    let guards: [(&str, &str); 3] = [
        (
            "write_conflict",
            "INSERT INTO write_conflicts
                (project_id, task_id, attempt, write_target, base_revision, state, created_at)
             VALUES ('project-a', 'task-1', 1, 'src/lib.rs', 'rev-1', 'open', ?1)",
        ),
        (
            "delegation",
            "INSERT INTO task_delegations
                (task_id, slot, project_id, attempt, task_version, lease_epoch, lease_owner,
                 required, state, started_at)
             VALUES ('task-1', 'slot-1', 'project-a', 1, 1, 1, 'worker-1', 1, 'started', ?1)",
        ),
        (
            "stagnation",
            "INSERT INTO stagnation_stops
                (project_id, task_id, ordinal, attempt, goal_version, report_seq, window_size,
                 outcome, strategy_version_at_stop, created_at)
             VALUES ('project-a', 'task-1', 2, 1, 1, 1, 2, 'stagnation_escalated', 0, ?1)",
        ),
    ];
    // Each guard is proven on its own database: a single seeded guard on the
    // earlier task must exclude it from both the peek and the claim.
    for (name, sql) in guards {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut db, clock, path) = open_db(&dir);
        let redactor = Redactor::empty();
        create(&mut db, "project-a", "task-1", &clock);
        create(&mut db, "project-a", "task-2", &clock);
        let raw = rusqlite::Connection::open(&path).expect("raw sqlite");
        raw.execute_batch("PRAGMA foreign_keys = OFF;")
            .expect("disable fk");
        raw.execute(sql, [NOW])
            .unwrap_or_else(|err| panic!("seed {name}: {err}"));
        drop(raw);

        assert_eq!(
            peek_id(&db, "project-a", NOW).as_deref(),
            Some("task-2"),
            "{name} guard must exclude task-1 from the peek"
        );
        let claimed = db
            .claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
            .expect("claim")
            .expect("claimed");
        assert_eq!(
            claimed.task.task_id, "task-2",
            "{name} guard must exclude task-1 from the claim"
        );
        let kept = db.get_task("project-a", "task-1").expect("task");
        assert_eq!(kept.status, TaskStatus::Queued, "{name}");
        assert_eq!(kept.version, 1, "{name}");
    }
}

#[test]
fn peek_refuses_like_claim_next_when_emergency_stop_is_active() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_db(&dir);
    let redactor = Redactor::empty();
    create(&mut db, "project-a", "task-1", &clock);
    db.activate_emergency_stop("owner", &clock)
        .expect("activate emergency stop");

    let peek_error = db
        .peek_claimable_task("project-a", NOW)
        .expect_err("peek refused");
    let claim_error = db
        .claim_next_task("project-a", "worker-1", 30, &clock, &redactor)
        .expect_err("claim refused");
    assert!(matches!(peek_error, StorageError::Emergency(_)));
    assert!(matches!(claim_error, StorageError::Emergency(_)));
    assert_eq!(peek_error.to_string(), claim_error.to_string());
    let task = db.get_task("project-a", "task-1").expect("task");
    assert_eq!(task.status, TaskStatus::Queued);
    assert_eq!(task.version, 1);
}

#[test]
fn peek_rejects_invalid_project_tokens() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db, _, _) = open_db(&dir);
    assert!(matches!(
        db.peek_claimable_task("bad project", NOW),
        Err(StorageError::InvalidInput(_))
    ));
    assert!(matches!(
        db.peek_claimable_task("", NOW),
        Err(StorageError::InvalidInput(_))
    ));
}

/// The claim transaction holds the gate itself: a caller that skipped the peek
/// still leases nothing while a started setup is not activated.
#[test]
fn claim_is_refused_while_setup_is_not_activated() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_unactivated_db(&dir);
    let redactor = Redactor::empty();
    create(&mut db, "project-a", "task-1", &clock);
    db.complete_setup_step("deployment_mode", &json!({"mode": "local"}), NOW)
        .expect("partial setup");

    assert!(matches!(
        db.claim_next_task("project-a", "worker-1", 30, &clock, &redactor),
        Err(StorageError::SetupIncomplete)
    ));
    assert!(matches!(
        db.claim_next_task_if_queued("project-a", "task-1", "worker-1", 30, &clock, &redactor),
        Err(StorageError::SetupIncomplete)
    ));
    let task = db.get_task("project-a", "task-1").expect("task");
    assert_eq!(task.status, TaskStatus::Queued);
    assert_eq!(task.lease_epoch, 0);
    assert!(
        db.get_lease("project-a", "task-1")
            .expect("lease")
            .is_none()
    );
}

/// No setup record row at all is incomplete: peek and every claim form refuse
/// without claiming, leasing or changing the queued task.
#[test]
fn no_setup_record_refuses_peek_and_claim_without_mutating_the_queue() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, _) = open_unactivated_db(&dir);
    let redactor = Redactor::empty();
    create(&mut db, "project-a", "task-1", &clock);

    assert!(matches!(
        db.claim_next_task("project-a", "worker-1", 30, &clock, &redactor),
        Err(StorageError::SetupIncomplete)
    ));
    assert!(matches!(
        db.claim_next_task_if_queued("project-a", "task-1", "worker-1", 30, &clock, &redactor),
        Err(StorageError::SetupIncomplete)
    ));
    assert!(matches!(
        db.peek_claimable_task("project-a", NOW),
        Err(StorageError::SetupIncomplete)
    ));
    let task = db.get_task("project-a", "task-1").expect("task");
    assert_eq!(task.status, TaskStatus::Queued);
    assert_eq!(task.version, 1);
    assert_eq!(task.lease_epoch, 0);
    assert!(
        db.get_lease("project-a", "task-1")
            .expect("lease")
            .is_none()
    );
}

/// A legacy database without setup tables is incomplete as well: neither the
/// read-only peek nor claim may treat a missing table as unrestricted.
#[test]
fn missing_setup_tables_refuse_peek_and_claim_without_mutating_the_queue() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut db, clock, path) = open_unactivated_db(&dir);
    let redactor = Redactor::empty();
    create(&mut db, "project-a", "task-1", &clock);
    drop(db);
    let raw = rusqlite::Connection::open(&path).expect("raw sqlite");
    raw.execute_batch("DROP TABLE setup_steps; DROP TABLE setup_record;")
        .expect("drop setup tables");
    drop(raw);
    let db = Database::open(&path).expect("open legacy");

    assert!(matches!(
        db.peek_claimable_task("project-a", NOW),
        Err(StorageError::SetupIncomplete)
    ));
    assert!(matches!(
        db.require_setup_activated(),
        Err(StorageError::SetupIncomplete)
    ));
    let mut db = db;
    assert!(matches!(
        db.claim_next_task("project-a", "worker-1", 30, &clock, &redactor),
        Err(StorageError::SetupIncomplete)
    ));
    let task = db.get_task("project-a", "task-1").expect("task");
    assert_eq!(task.status, TaskStatus::Queued);
    assert_eq!(task.version, 1);
    assert_eq!(task.lease_epoch, 0);
    assert!(
        db.get_lease("project-a", "task-1")
            .expect("lease")
            .is_none()
    );
}
