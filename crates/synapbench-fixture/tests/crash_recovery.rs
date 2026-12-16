use std::path::PathBuf;
use std::process::Command;

use synapbench_core::clock::FixedClock;
use synapbench_core::ids::DeterministicRandom;
use synapbench_core::redaction::Redactor;
use synapbench_storage::{
    Database, JournalState, ReadBackMode, RecoveryOutcome, ReplayOutcome, SqliteEffectReceiver,
};

const NOW: i64 = 1_767_225_600;

fn fixture_bin() -> &'static str {
    env!("CARGO_BIN_EXE_synapbench-fixture")
}

fn temp_paths(dir: &tempfile::TempDir) -> (PathBuf, PathBuf) {
    (
        dir.path().join("runtime.sqlite"),
        dir.path().join("receiver.sqlite"),
    )
}

#[test]
fn crash_after_effect_recovers_single_effect_without_redispatch() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db_path, receiver_path) = temp_paths(&dir);
    let status = Command::new(fixture_bin())
        .args([
            "crash-after-effect",
            "--db",
            db_path.to_str().expect("db path"),
            "--receiver-db",
            receiver_path.to_str().expect("receiver path"),
        ])
        .status()
        .expect("run fixture");
    assert_eq!(status.code(), Some(86), "fixture must crash before confirm");

    // The remote effect exists exactly once, while the runtime crashed before
    // committing local confirmation.
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut random = DeterministicRandom::new(99);
    let mut db = Database::open_migrated(&db_path, &clock, &mut random).expect("open runtime");
    let journal = db.get_journal("idem-1").expect("journal");
    assert_eq!(journal.state, JournalState::Dispatched);
    let mut receiver =
        SqliteEffectReceiver::open(&receiver_path, ReadBackMode::Authoritative).expect("receiver");
    assert_eq!(receiver.applied_count("idem-1").expect("count"), 1);
    assert_eq!(receiver.total_effects().expect("total"), 1);

    let outcomes = db
        .recover_task("project-a", "task-1", &mut receiver, &clock, &redactor)
        .expect("recover");
    assert_eq!(
        outcomes,
        vec![RecoveryOutcome::ConfirmedFromReadBack {
            idem_key: "idem-1".to_string()
        }]
    );
    assert_eq!(
        db.get_journal("idem-1").expect("journal").state,
        JournalState::Reconciled
    );
    assert_eq!(receiver.applied_count("idem-1").expect("count"), 1);
    assert_eq!(receiver.dispatch_calls(), 0, "recovery must not dispatch");
    assert_eq!(receiver.read_back_calls(), 1);

    let events = match db.replay("project-a", "task-1", None).expect("replay") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    let last = events.last().expect("last event");
    assert_eq!(
        last.event_type,
        synapbench_core::event::EventType::EffectReconciled
    );
    let task = db.get_task("project-a", "task-1").expect("task");
    assert_eq!(last.state_version, task.version);

    // Repeated recovery leaves the single effect untouched.
    let outcomes = db
        .recover_task("project-a", "task-1", &mut receiver, &clock, &redactor)
        .expect("recover again");
    assert_eq!(
        outcomes,
        vec![RecoveryOutcome::SkippedFinal {
            idem_key: "idem-1".to_string()
        }]
    );
    assert_eq!(receiver.applied_count("idem-1").expect("count"), 1);
    assert_eq!(receiver.dispatch_calls(), 0);
}

#[test]
fn crash_after_effect_with_withheld_read_back_waits_for_reconciliation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db_path, receiver_path) = temp_paths(&dir);
    let status = Command::new(fixture_bin())
        .args([
            "crash-after-effect",
            "--db",
            db_path.to_str().expect("db path"),
            "--receiver-db",
            receiver_path.to_str().expect("receiver path"),
        ])
        .status()
        .expect("run fixture");
    assert_eq!(status.code(), Some(86));

    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut random = DeterministicRandom::new(99);
    let mut db = Database::open_migrated(&db_path, &clock, &mut random).expect("open runtime");
    let mut receiver =
        SqliteEffectReceiver::open(&receiver_path, ReadBackMode::Withheld).expect("receiver");
    let outcomes = db
        .recover_task("project-a", "task-1", &mut receiver, &clock, &redactor)
        .expect("recover");
    assert_eq!(
        outcomes,
        vec![RecoveryOutcome::MarkedUncertain {
            idem_key: "idem-1".to_string(),
            reason: "read_back_unavailable".to_string()
        }]
    );
    assert_eq!(
        db.get_journal("idem-1").expect("journal").state,
        JournalState::Uncertain
    );
    let task = db.get_task("project-a", "task-1").expect("task");
    assert_eq!(task.status, synapbench_core::task::TaskStatus::Reconciling);
    assert_eq!(receiver.applied_count("idem-1").expect("count"), 1);
    assert_eq!(receiver.dispatch_calls(), 0);

    // Still uncertain: even when authoritative read-back returns, automatic
    // recovery must not touch the effect.
    let mut receiver =
        SqliteEffectReceiver::open(&receiver_path, ReadBackMode::Authoritative).expect("receiver");
    let outcomes = db
        .recover_task("project-a", "task-1", &mut receiver, &clock, &redactor)
        .expect("recover again");
    assert_eq!(
        outcomes,
        vec![RecoveryOutcome::SkippedUncertain {
            idem_key: "idem-1".to_string()
        }]
    );
    assert_eq!(receiver.dispatch_calls(), 0);
    assert_eq!(receiver.applied_count("idem-1").expect("count"), 1);
}

#[test]
fn demo_reproduces_migration_and_replay() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("demo.sqlite");
    let output = Command::new(fixture_bin())
        .args(["demo", "--db", db_path.to_str().expect("db path")])
        .output()
        .expect("run demo");
    assert!(
        output.status.success(),
        "demo failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).expect("demo output json");
    assert_eq!(json["result"], "ok");
    assert_eq!(json["events"], 4);
    assert_eq!(json["replay_after_cursor"], 0);
}
