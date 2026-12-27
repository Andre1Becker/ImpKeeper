//! Recorded execution replay view (Q275): read-only, project-scoped, paged.

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_storage::{Database, MAX_REPLAY_VIEW_EVENTS, NewEffect, StorageError};
use serde_json::json;

#[test]
fn view_reads_a_recorded_run_without_writing_or_resolving_effects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("db");
    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut db =
        Database::open_migrated(&path, &clock, &mut DeterministicRandom::new(1)).expect("open");
    db.create_task_with_goal("project-a", "task", "goal", &clock, &redactor)
        .expect("task");
    let payload = json!({"target": "x"});
    db.prepare_effect(
        &NewEffect {
            project_id: "project-a",
            task_id: "task",
            idem_key: "k1",
            effect_id: "e1",
            payload: &payload,
        },
        &clock,
        &redactor,
    )
    .expect("prepare");
    db.try_mark_dispatched("k1", &clock, &redactor)
        .expect("dispatch");
    drop(db);

    let db = Database::open_read_only(&path).expect("read only");
    let view = db.replay_view("project-a", "task", 0).expect("view");
    assert_eq!(view.attempts.len(), 1);
    assert_eq!(view.checkpoints[0].state["goal"], "goal");
    assert_eq!(view.effects.len(), 1);
    assert_eq!(view.effects[0].payload, payload);
    assert!(view.fork.is_none() && view.truncated.is_empty());
    assert!(view.events.windows(2).all(|pair| pair[0].seq < pair[1].seq));
    assert_eq!(view.next_after_seq, None);
    // The dispatched effect stays unresolved and repeated reads are identical.
    assert_eq!(db.replay_view("project-a", "task", 0).expect("again"), view);

    let last = view.events.last().expect("events").seq;
    let tail = db.replay_view("project-a", "task", last).expect("tail");
    assert!(tail.events.is_empty());

    assert!(matches!(
        db.replay_view("project-b", "task", 0),
        Err(StorageError::ProjectMismatch { .. })
    ));
}

#[test]
fn view_pages_events_and_reports_the_retention_floor() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("db");
    let clock = FixedClock::new(100);
    let mut db =
        Database::open_migrated(&path, &clock, &mut DeterministicRandom::new(1)).expect("open");
    db.create_task("project-a", "task", &clock, &Redactor::empty())
        .expect("task");
    drop(db);
    let conn = rusqlite::Connection::open(&path).expect("raw");
    conn.execute_batch(&format!(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {MAX_REPLAY_VIEW_EVENTS})
         INSERT INTO events (project_id, task_id, type, payload_json, state_version, created_at, schema_version)
         SELECT e.project_id, e.task_id, e.type, e.payload_json, e.state_version, e.created_at, e.schema_version
         FROM n, (SELECT * FROM events ORDER BY seq LIMIT 1) e;
         INSERT INTO retention_floor VALUES ('project-a', 'task', 1);"
    ))
    .expect("seed");
    drop(conn);

    let db = Database::open_read_only(&path).expect("read only");
    let first = db.replay_view("project-a", "task", 0).expect("page");
    assert_eq!(first.events.len(), MAX_REPLAY_VIEW_EVENTS);
    assert_eq!(first.retained_from_seq, Some(1));
    let after = first.next_after_seq.expect("more");
    let second = db.replay_view("project-a", "task", after).expect("page 2");
    assert_eq!(second.events.len(), 1);
    assert_eq!(second.next_after_seq, None);
}
