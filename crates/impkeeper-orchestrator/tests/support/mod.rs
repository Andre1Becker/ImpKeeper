//! Test-only explicit setup activation with the existing public storage API.
//! Activation records all mandatory steps once, without bypassing production
//! gates or changing schema fixtures.

// Each integration-test target compiles this module independently.
#![allow(dead_code)]

use std::path::Path;

use impkeeper_core::EVENT_SCHEMA_VERSION;
use impkeeper_core::clock::Clock;
use impkeeper_core::event::EventType;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_orchestrator::Orchestrator;
use impkeeper_storage::{ClaimedTask, Database, setup::SETUP_STEPS};
use serde_json::json;

/// Records every mandatory setup step and activates the record.
pub fn activate_database(db: &mut Database) {
    let record = db.setup_record().expect("fixture setup record");
    if record
        .as_ref()
        .is_some_and(|record| record.activated_at.is_some())
    {
        return;
    }
    for step in SETUP_STEPS {
        if record
            .as_ref()
            .is_some_and(|record| record.step(step).is_some())
        {
            continue;
        }
        db.complete_setup_step(step, &json!({}), 0)
            .expect("fixture setup step");
    }
    db.activate_setup(0).expect("fixture setup activation");
}

/// Activates the orchestrator database through the existing public API.
pub fn activate_orchestrator(orch: &mut Orchestrator) {
    activate_database(orch.database_mut());
}

/// Seeds the durable state of a claimed task on a pre-setup database (for
/// legacy-schema migration fixtures that cannot activate setup before schema
/// 46 exists). Uses the real task, lease, attempt and event rows and returns
/// the claimed view the public API would load.
pub fn legacy_claim(
    db: &mut Database,
    path: &Path,
    target: (&str, &str),
    owner: &str,
    lease_seconds: u32,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> ClaimedTask {
    let (project, task) = target;
    if db.get_task(project, task).is_err() {
        db.create_task(project, task, clock, redactor)
            .expect("fixture task");
    }
    let before = db.get_task(project, task).expect("fixture task");
    let now = clock.now_unix_seconds();
    let version = before.version + 1;
    let epoch = before.lease_epoch + 1;
    let expires_at = now + i64::from(lease_seconds);
    {
        let raw = rusqlite::Connection::open(path).expect("raw fixture db");
        raw.execute(
            "UPDATE tasks
             SET status = 'running', wait_reason = NULL, next_eligible_at = NULL,
                 version = ?1, lease_epoch = ?2, updated_at = ?3
             WHERE project_id = ?4 AND task_id = ?5",
            rusqlite::params![i64::from(version), i64::from(epoch), now, project, task],
        )
        .expect("fixture claim state");
        raw.execute(
            "INSERT INTO task_leases
                (task_id, project_id, owner, lease_epoch, acquired_at, expires_at, heartbeat_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?5)",
            rusqlite::params![task, project, owner, i64::from(epoch), now, expires_at],
        )
        .expect("fixture lease");
        let payload = json!({
            "from": before.status.as_str(),
            "to": "running",
            "reason": "lease_acquired",
            "owner": owner,
            "lease_epoch": epoch,
            "attempt": before.attempt,
        });
        raw.execute(
            "INSERT INTO events
                (project_id, task_id, type, payload_json, state_version, created_at, schema_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                project,
                task,
                EventType::TaskStatusChanged.as_str(),
                payload.to_string(),
                i64::from(version),
                now,
                i64::from(EVENT_SCHEMA_VERSION)
            ],
        )
        .expect("fixture claim event");
    }
    let task = db.get_task(project, task).expect("fixture task");
    let lease = db
        .get_lease(project, &task.task_id)
        .expect("fixture lease")
        .expect("fixture lease row");
    let attempt = db
        .list_attempts(project, &task.task_id)
        .expect("fixture attempts")
        .into_iter()
        .find(|attempt| attempt.attempt_number == task.attempt)
        .expect("fixture attempt");
    ClaimedTask {
        task,
        lease,
        attempt,
    }
}
