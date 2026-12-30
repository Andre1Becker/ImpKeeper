//! Fixture-backed tests for named-resource fenced leases (orchestrator
//! contract 39, schema 36, ADR 0149): durability, exclusive/shared matrix,
//! stale fencing, two-connection race, project isolation, validation,
//! transaction rollback, migration upgrade/schema guard and canary absence.

mod support;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::event::EventType;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_storage::{
    Database, LeaseProof, MIGRATIONS, RESOURCE_ARBITRATION_SCHEMA_REASON, ReplayOutcome,
    ResourceAcquireOutcome, ResourceAcquireRequest, ResourceKind, ResourceLeaseMode,
    ResourceLeaseState, ResourceReleaseRequest, ResourceRenewRequest, StorageError,
};
use rusqlite::Connection;
use serde_json::{Value, json};

const PROJECT: &str = "project-a";
const OTHER: &str = "project-b";
const TASK_A: &str = "task-a";
const TASK_B: &str = "task-b";
const T: i64 = 1_767_225_600;
const DEVICE: &str = "printer-1";

fn open_db(path: &Path, clock: &FixedClock) -> Database {
    let mut random = DeterministicRandom::new(42);
    let mut db = Database::open_migrated(path, clock, &mut random).expect("open migrated");
    support::activate_setup(&mut db);
    db
}

fn storage_label<T>(result: Result<T, StorageError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected refusal"),
        Err(StorageError::Resource(reason)) => reason,
        Err(StorageError::StaleLease { .. }) => "stale_lease",
        Err(StorageError::LeaseExpired { .. }) => "lease_expired",
        Err(StorageError::LeaseNotFound { .. }) => "lease_not_found",
        Err(StorageError::VersionConflict { .. }) => "version_conflict",
        Err(StorageError::InvalidTaskTransition { .. }) => "invalid_transition",
        Err(StorageError::TaskNotFound { .. }) => "task_not_found",
        Err(StorageError::ProjectMismatch { .. }) => "project_mismatch",
        Err(StorageError::Redaction(_)) => "redaction_failed",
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

fn event_count(db: &Database, project: &str, task: &str) -> usize {
    match db.replay(project, task, None).expect("replay") {
        ReplayOutcome::Events(page) => page.events.len(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

fn resource_label(outcome: &ResourceAcquireOutcome) -> (&'static str, u32) {
    match outcome {
        ResourceAcquireOutcome::Acquired { lease, .. } => ("acquired", lease.lease_epoch),
        ResourceAcquireOutcome::Waiting { task, .. } => {
            assert_eq!(task.status, TaskStatus::Waiting);
            assert_eq!(task.wait_reason.as_deref(), Some("resource"));
            ("waiting", task.version)
        }
    }
}

fn claim_tasks(db: &mut Database, project: &str, tasks: &[(&str, &str)], clock: &FixedClock) {
    let redactor = Redactor::empty();
    for (task, _) in tasks {
        db.create_task(project, task, clock, &redactor)
            .expect("create task");
    }
    for (_, owner) in tasks {
        db.claim_next_task(project, owner, 120, clock, &redactor)
            .expect("claim")
            .expect("claimed task");
    }
}

#[allow(clippy::too_many_arguments)]
fn acquire_request<'a>(
    project: &'a str,
    task: &'a str,
    expected_version: u32,
    kind: ResourceKind,
    name: &'a str,
    mode: ResourceLeaseMode,
    lease_seconds: u32,
    wait_retry_seconds: u32,
) -> ResourceAcquireRequest<'a> {
    ResourceAcquireRequest {
        project_id: project,
        task_id: task,
        expected_version,
        kind,
        name,
        mode,
        lease_seconds,
        wait_retry_seconds,
    }
}

#[test]
fn exclusive_lease_persists_across_reopen_and_contention_waits_until_expiry() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("resource.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    claim_tasks(
        &mut db,
        PROJECT,
        &[(TASK_A, "owner-a"), (TASK_B, "owner-b")],
        &clock,
    );
    let task_a = db.get_task(PROJECT, TASK_A).expect("task-a");
    assert_eq!(task_a.version, 2);

    let acquired = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                TASK_A,
                task_a.version,
                ResourceKind::Device,
                DEVICE,
                ResourceLeaseMode::Exclusive,
                30,
                5,
            ),
            LeaseProof {
                owner: "owner-a",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("acquire");
    let ResourceAcquireOutcome::Acquired { lease, task } = acquired else {
        panic!("expected acquired");
    };
    assert_eq!(lease.lease_epoch, 1);
    assert_eq!(lease.task_lease_epoch, 1);
    assert_eq!(lease.mode, ResourceLeaseMode::Exclusive);
    assert_eq!(lease.state, ResourceLeaseState::Active);
    assert_eq!(lease.acquired_at, T);
    assert_eq!(lease.expires_at, T + 30);
    assert_eq!(task.status, TaskStatus::Running);
    assert_eq!(task.version, task_a.version);
    assert!(db.get_lease(PROJECT, TASK_A).expect("lease").is_some());

    // Save a checkpoint for the waiter so ordinary waiting requeue can run.
    db.save_checkpoint(PROJECT, TASK_B, 0, &json!({"step": 0}), &clock, &redactor)
        .expect("checkpoint waiter");
    let task_b = db
        .get_task(PROJECT, TASK_B)
        .expect("task-b after checkpoint");

    // Reopen the database: the durable lease survives.
    drop(db);
    let mut db = open_db(&path, &clock);
    let rows = db
        .list_resource_leases(PROJECT, ResourceKind::Device, DEVICE)
        .expect("list");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].lease_epoch, 1);
    assert_eq!(rows[0].state, ResourceLeaseState::Active);

    // Second task contends on the exclusive resource and becomes visibly
    // waiting without disturbing the first task or receiving a lease.
    let waiting = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                TASK_B,
                task_b.version,
                ResourceKind::Device,
                DEVICE,
                ResourceLeaseMode::Exclusive,
                30,
                5,
            ),
            LeaseProof {
                owner: "owner-b",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("contention");
    let ResourceAcquireOutcome::Waiting {
        task: waiting_task,
        next_eligible_at,
        holder_count,
    } = waiting
    else {
        panic!("expected waiting outcome");
    };
    assert_eq!(waiting_task.status, TaskStatus::Waiting);
    assert_eq!(waiting_task.wait_reason.as_deref(), Some("resource"));
    assert_eq!(waiting_task.resume_policy, ResumePolicy::Auto);
    assert_eq!(waiting_task.next_eligible_at, Some(T + 5));
    assert_eq!(waiting_task.version, task_b.version + 1);
    assert_eq!(next_eligible_at, T + 5);
    assert_eq!(holder_count, 1);
    assert_eq!(
        waiting_task
            .status
            .boundary_label(Some(WaitReason::Resource)),
        "waitingForResource"
    );
    assert!(db.get_lease(PROJECT, TASK_B).expect("lease b").is_none());
    let first = db.get_task(PROJECT, TASK_A).expect("task-a unaffected");
    assert_eq!(first.status, TaskStatus::Running);
    assert_eq!(first.version, 2);
    assert_eq!(first.wait_reason, None);
    assert!(db.get_lease(PROJECT, TASK_A).expect("lease a").is_some());
    assert_eq!(
        db.list_resource_leases(PROJECT, ResourceKind::Device, DEVICE)
            .expect("list after contention")
            .len(),
        1
    );
    let waiting_events = match db.replay(PROJECT, TASK_B, None).expect("replay b") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("resync"),
    };
    let last = waiting_events.last().expect("last event");
    assert_eq!(last.event_type, EventType::TaskStatusChanged);
    assert_eq!(last.payload["reason"], "resource");
    assert_eq!(last.payload["resource_kind"], "device");
    assert_eq!(last.payload["resource_name"], DEVICE);

    // At its due time the waiting task is requeued by the ordinary wait path.
    clock.set(T + 5);
    let queued = db
        .requeue_waiting(PROJECT, TASK_B, waiting_task.version, &clock, &redactor)
        .expect("requeue waiter when due");
    assert_eq!(queued.status, TaskStatus::Queued);
    let claimed_b = db
        .claim_next_task(PROJECT, "owner-b", 120, &clock, &redactor)
        .expect("claim")
        .expect("waiter claimed");
    let wait_for_b = db.get_task(PROJECT, TASK_B).expect("task-b queued");
    let old_lease = db
        .list_resource_leases(PROJECT, ResourceKind::Device, DEVICE)
        .expect("list before expiry");
    assert_eq!(old_lease[0].state, ResourceLeaseState::Active);
    assert!(old_lease[0].expires_at > T + 5);

    // Advance past the holder timeout: the re-claimed waiter's acquisition
    // expires the old lease deterministically and gets the next epoch.
    clock.set(T + 31);
    let reacquired = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                TASK_B,
                wait_for_b.version,
                ResourceKind::Device,
                DEVICE,
                ResourceLeaseMode::Exclusive,
                30,
                5,
            ),
            LeaseProof {
                owner: "owner-b",
                lease_epoch: claimed_b.lease.lease_epoch,
            },
            &clock,
            &redactor,
        )
        .expect("acquire after expiry");
    let ResourceAcquireOutcome::Acquired { lease, .. } = reacquired else {
        panic!("expected acquired after expiry");
    };
    assert_eq!(lease.lease_epoch, 2);
    assert_eq!(lease.task_lease_epoch, claimed_b.lease.lease_epoch);
    assert_eq!(lease.expires_at, T + 61);
    let rows = db
        .list_resource_leases(PROJECT, ResourceKind::Device, DEVICE)
        .expect("list final");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].lease_epoch, 1);
    assert_eq!(rows[0].state, ResourceLeaseState::Expired);
    assert_eq!(rows[0].ended_at, Some(T + 31));
    assert_eq!(rows[1].lease_epoch, 2);
    assert_eq!(rows[1].state, ResourceLeaseState::Active);
    let first = db
        .get_task(PROJECT, TASK_A)
        .expect("task-a still unaffected");
    assert_eq!(first.status, TaskStatus::Running);
    assert_eq!(first.version, 2);

    // Event ordering: holder expiry event precedes the new holder acquire
    // event, and task-a keeps its original acquired event first.
    let events_a = match db.replay(PROJECT, TASK_A, None).expect("replay a") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("resync"),
    };
    let resource_events_a: Vec<_> = events_a
        .iter()
        .filter(|event| event.event_type == EventType::ResourceLeaseChanged)
        .collect();
    assert_eq!(resource_events_a.len(), 2);
    assert_eq!(resource_events_a[0].payload["action"], "acquired");
    assert_eq!(resource_events_a[0].payload["lease_epoch"], 1);
    assert_eq!(resource_events_a[1].payload["action"], "expired");
    assert_eq!(resource_events_a[1].payload["lease_epoch"], 1);
    let events_b = match db.replay(PROJECT, TASK_B, None).expect("replay b 2") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("resync"),
    };
    let resource_events_b: Vec<_> = events_b
        .iter()
        .filter(|event| event.event_type == EventType::ResourceLeaseChanged)
        .collect();
    assert_eq!(resource_events_b.len(), 1);
    assert_eq!(resource_events_b[0].payload["action"], "acquired");
    assert_eq!(resource_events_b[0].payload["lease_epoch"], 2);
    assert!(
        resource_events_a[1].seq < resource_events_b[0].seq,
        "expiry event must precede new acquisition"
    );

    // Reopen once more and verify the durable ledger state.
    drop(db);
    let db = open_db(&path, &clock);
    let rows = db
        .list_resource_leases(PROJECT, ResourceKind::Device, DEVICE)
        .expect("list reopened");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].state, ResourceLeaseState::Active);
    assert_eq!(rows[1].lease_epoch, 2);
}

#[test]
fn shared_and_exclusive_compatibility_matrix_and_same_task_refusal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("matrix.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    claim_tasks(
        &mut db,
        PROJECT,
        &[
            ("task-1", "owner-1"),
            ("task-2", "owner-2"),
            ("task-3", "owner-3"),
            ("task-4", "owner-4"),
        ],
        &clock,
    );
    let task1 = db.get_task(PROJECT, "task-1").expect("task1");
    let task2 = db.get_task(PROJECT, "task-2").expect("task2");
    let task3 = db.get_task(PROJECT, "task-3").expect("task3");
    let task4 = db.get_task(PROJECT, "task-4").expect("task4");

    // shared + shared allowed
    let shared1 = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                "task-1",
                task1.version,
                ResourceKind::Account,
                "acct-1",
                ResourceLeaseMode::Shared,
                60,
                10,
            ),
            LeaseProof {
                owner: "owner-1",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("shared 1");
    assert_eq!(resource_label(&shared1), ("acquired", 1));
    let shared2 = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                "task-2",
                task2.version,
                ResourceKind::Account,
                "acct-1",
                ResourceLeaseMode::Shared,
                60,
                10,
            ),
            LeaseProof {
                owner: "owner-2",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("shared 2");
    assert_eq!(resource_label(&shared2), ("acquired", 2));

    // shared + exclusive blocked
    let blocked_exclusive = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                "task-3",
                task3.version,
                ResourceKind::Account,
                "acct-1",
                ResourceLeaseMode::Exclusive,
                60,
                10,
            ),
            LeaseProof {
                owner: "owner-3",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("shared/exclusive contention");
    assert_eq!(
        resource_label(&blocked_exclusive),
        ("waiting", task3.version + 1)
    );
    assert_eq!(
        db.list_resource_leases(PROJECT, ResourceKind::Account, "acct-1")
            .expect("list acct")
            .len(),
        2
    );

    // exclusive + exclusive blocked on a fresh resource
    let exclusive1 = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                "task-1",
                task1.version,
                ResourceKind::Host,
                "web-1",
                ResourceLeaseMode::Exclusive,
                60,
                10,
            ),
            LeaseProof {
                owner: "owner-1",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("exclusive 1");
    assert_eq!(resource_label(&exclusive1), ("acquired", 1));
    let exclusive2 = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                "task-2",
                task2.version,
                ResourceKind::Host,
                "web-1",
                ResourceLeaseMode::Exclusive,
                60,
                10,
            ),
            LeaseProof {
                owner: "owner-2",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("exclusive contention");
    assert_eq!(resource_label(&exclusive2), ("waiting", task2.version + 1));

    // Same-task duplicate active lease fails closed with no mutation.
    let before_version = db.get_task(PROJECT, "task-1").expect("t1").version;
    let before_events = event_count(&db, PROJECT, "task-1");
    let duplicate = db.acquire_resource_lease(
        &acquire_request(
            PROJECT,
            "task-1",
            before_version,
            ResourceKind::Account,
            "acct-1",
            ResourceLeaseMode::Shared,
            60,
            10,
        ),
        LeaseProof {
            owner: "owner-1",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(duplicate), "resource_lease_exists");
    assert_eq!(
        db.get_task(PROJECT, "task-1").expect("t1").version,
        before_version
    );
    assert_eq!(event_count(&db, PROJECT, "task-1"), before_events);

    // A task waiting on a new resource releases its other active leases.
    let task4_acquired = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                "task-4",
                task4.version,
                ResourceKind::BrowserProfile,
                "profile-1",
                ResourceLeaseMode::Exclusive,
                60,
                10,
            ),
            LeaseProof {
                owner: "owner-4",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("task-4 profile");
    assert_eq!(resource_label(&task4_acquired), ("acquired", 1));
    let task4_contend = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                "task-4",
                task4.version,
                ResourceKind::Host,
                "web-1",
                ResourceLeaseMode::Exclusive,
                60,
                10,
            ),
            LeaseProof {
                owner: "owner-4",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("task-4 contention");
    assert_eq!(
        resource_label(&task4_contend),
        ("waiting", task4.version + 1)
    );
    let profile_rows = db
        .list_resource_leases(PROJECT, ResourceKind::BrowserProfile, "profile-1")
        .expect("profile rows");
    assert_eq!(profile_rows.len(), 1);
    assert_eq!(profile_rows[0].state, ResourceLeaseState::Released);
    assert_eq!(profile_rows[0].ended_at, Some(T));
}

#[test]
fn stale_renew_and_release_are_refused_without_mutation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("stale.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    claim_tasks(&mut db, PROJECT, &[(TASK_A, "owner-a")], &clock);
    let task_a = db.get_task(PROJECT, TASK_A).expect("task-a");
    let acquired = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                TASK_A,
                task_a.version,
                ResourceKind::Device,
                DEVICE,
                ResourceLeaseMode::Exclusive,
                30,
                5,
            ),
            LeaseProof {
                owner: "owner-a",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("acquire");
    assert_eq!(resource_label(&acquired), ("acquired", 1));

    // Current renew succeeds and extends heartbeat/expiry.
    clock.set(T + 10);
    let renewed = db
        .renew_resource_lease(
            &ResourceRenewRequest {
                project_id: PROJECT,
                task_id: TASK_A,
                kind: ResourceKind::Device,
                name: DEVICE,
                lease_epoch: 1,
                lease_seconds: 20,
            },
            LeaseProof {
                owner: "owner-a",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("renew");
    assert_eq!(renewed.heartbeat_at, T + 10);
    assert_eq!(renewed.expires_at, T + 30);
    assert_eq!(renewed.state, ResourceLeaseState::Active);

    // After expiry, renew and release refuse and leave the row unchanged.
    clock.set(T + 30);
    let before_events = event_count(&db, PROJECT, TASK_A);
    let expired_renew = db.renew_resource_lease(
        &ResourceRenewRequest {
            project_id: PROJECT,
            task_id: TASK_A,
            kind: ResourceKind::Device,
            name: DEVICE,
            lease_epoch: 1,
            lease_seconds: 20,
        },
        LeaseProof {
            owner: "owner-a",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(expired_renew), "resource_lease_expired");
    let expired_release = db.release_resource_lease(
        &ResourceReleaseRequest {
            project_id: PROJECT,
            task_id: TASK_A,
            kind: ResourceKind::Device,
            name: DEVICE,
            lease_epoch: 1,
        },
        LeaseProof {
            owner: "owner-a",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(expired_release), "resource_lease_expired");
    let unchanged = db
        .list_resource_leases(PROJECT, ResourceKind::Device, DEVICE)
        .expect("list unchanged");
    assert_eq!(unchanged.len(), 1);
    assert_eq!(unchanged[0].state, ResourceLeaseState::Active);
    assert_eq!(unchanged[0].heartbeat_at, T + 10);
    assert_eq!(unchanged[0].expires_at, T + 30);
    assert_eq!(unchanged[0].ended_at, None);
    assert_eq!(event_count(&db, PROJECT, TASK_A), before_events);
    assert_eq!(db.get_task(PROJECT, TASK_A).expect("task").version, 2);

    // Replacement by a successor: a second task sweeps the expired row and
    // acquires epoch 2. The old owner cannot renew or release the successor.
    clock.set(T + 40);
    let redactor = Redactor::empty();
    let task_b_version = {
        db.create_task(PROJECT, TASK_B, &clock, &redactor)
            .expect("create b");
        let claimed = db
            .claim_next_task(PROJECT, "owner-b", 120, &clock, &redactor)
            .expect("claim b")
            .expect("claimed b");
        assert_eq!(claimed.task.task_id, TASK_B);
        claimed.task.version
    };
    let successor = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                TASK_B,
                task_b_version,
                ResourceKind::Device,
                DEVICE,
                ResourceLeaseMode::Exclusive,
                30,
                5,
            ),
            LeaseProof {
                owner: "owner-b",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("successor acquire");
    assert_eq!(resource_label(&successor), ("acquired", 2));
    let task_b_before = event_count(&db, PROJECT, TASK_B);
    let successor_rows = db
        .list_resource_leases(PROJECT, ResourceKind::Device, DEVICE)
        .expect("rows after successor");
    assert_eq!(successor_rows.len(), 2);
    assert_eq!(successor_rows[0].state, ResourceLeaseState::Expired);
    assert_eq!(successor_rows[1].state, ResourceLeaseState::Active);

    // Old owner with its still-current task lease: own epoch reports expired,
    // successor epoch reports stale; successor row and events unchanged.
    clock.set(T + 45);
    let own_epoch_renew = db.renew_resource_lease(
        &ResourceRenewRequest {
            project_id: PROJECT,
            task_id: TASK_A,
            kind: ResourceKind::Device,
            name: DEVICE,
            lease_epoch: 1,
            lease_seconds: 20,
        },
        LeaseProof {
            owner: "owner-a",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(own_epoch_renew), "resource_lease_expired");
    let own_epoch_release = db.release_resource_lease(
        &ResourceReleaseRequest {
            project_id: PROJECT,
            task_id: TASK_A,
            kind: ResourceKind::Device,
            name: DEVICE,
            lease_epoch: 1,
        },
        LeaseProof {
            owner: "owner-a",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(own_epoch_release), "resource_lease_expired");
    let successor_renew = db.renew_resource_lease(
        &ResourceRenewRequest {
            project_id: PROJECT,
            task_id: TASK_A,
            kind: ResourceKind::Device,
            name: DEVICE,
            lease_epoch: 2,
            lease_seconds: 20,
        },
        LeaseProof {
            owner: "owner-a",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(successor_renew), "resource_lease_stale");
    let successor_release = db.release_resource_lease(
        &ResourceReleaseRequest {
            project_id: PROJECT,
            task_id: TASK_A,
            kind: ResourceKind::Device,
            name: DEVICE,
            lease_epoch: 2,
        },
        LeaseProof {
            owner: "owner-a",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(successor_release), "resource_lease_stale");
    assert_eq!(event_count(&db, PROJECT, TASK_B), task_b_before);
    assert_eq!(
        db.list_resource_leases(PROJECT, ResourceKind::Device, DEVICE)
            .expect("rows unchanged")
            .iter()
            .filter(|row| row.state == ResourceLeaseState::Active)
            .count(),
        1
    );

    // Task lease replacement fences the old owner before resource lookup.
    clock.set(T + 161);
    let reclaimed = db
        .reclaim_stale_lease(PROJECT, TASK_B, &clock, &redactor)
        .expect("reclaim task-b");
    assert_eq!(reclaimed.status, TaskStatus::Queued);
    let reclaimed_b = db
        .claim_next_task(PROJECT, "owner-b2", 120, &clock, &redactor)
        .expect("reclaim claim")
        .expect("claimed again");
    assert_eq!(reclaimed_b.lease.lease_epoch, 2);
    let stale_task_lease = db.release_resource_lease(
        &ResourceReleaseRequest {
            project_id: PROJECT,
            task_id: TASK_B,
            kind: ResourceKind::Device,
            name: DEVICE,
            lease_epoch: 2,
        },
        LeaseProof {
            owner: "owner-b",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(stale_task_lease), "stale_lease");
    let new_task_lease_old_resource_epoch = db.renew_resource_lease(
        &ResourceRenewRequest {
            project_id: PROJECT,
            task_id: TASK_B,
            kind: ResourceKind::Device,
            name: DEVICE,
            lease_epoch: 2,
            lease_seconds: 20,
        },
        LeaseProof {
            owner: "owner-b2",
            lease_epoch: 2,
        },
        &clock,
        &redactor,
    );
    assert_eq!(
        storage_label(new_task_lease_old_resource_epoch),
        "resource_lease_stale"
    );
}

#[derive(Debug)]
enum RaceOutcome {
    Acquired { task: String, epoch: u32 },
    Waiting { task: String },
    Error(String),
}

#[test]
fn two_real_connections_race_an_exclusive_acquisition() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("race.sqlite");
    let clock = FixedClock::new(T);
    let mut db = open_db(&path, &clock);
    claim_tasks(
        &mut db,
        PROJECT,
        &[(TASK_A, "owner-a"), (TASK_B, "owner-b")],
        &clock,
    );
    drop(db);

    let barrier = Arc::new(Barrier::new(2));
    let handles: Vec<_> = [(TASK_A, "owner-a", 2u32), (TASK_B, "owner-b", 2u32)]
        .into_iter()
        .map(|(task, owner, version)| {
            let path: PathBuf = path.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                let clock = FixedClock::new(T);
                let redactor = Redactor::empty();
                let mut db = Database::open(&path).expect("thread connection");
                let request = acquire_request(
                    PROJECT,
                    task,
                    version,
                    ResourceKind::ExternalApiTarget,
                    "api.example.com:443",
                    ResourceLeaseMode::Exclusive,
                    60,
                    10,
                );
                barrier.wait();
                match db.acquire_resource_lease(
                    &request,
                    LeaseProof {
                        owner,
                        lease_epoch: 1,
                    },
                    &clock,
                    &redactor,
                ) {
                    Ok(ResourceAcquireOutcome::Acquired { lease, .. }) => RaceOutcome::Acquired {
                        task: task.to_string(),
                        epoch: lease.lease_epoch,
                    },
                    Ok(ResourceAcquireOutcome::Waiting {
                        task: wait_task, ..
                    }) => RaceOutcome::Waiting {
                        task: wait_task.task_id,
                    },
                    Err(error) => RaceOutcome::Error(format!("{error:?}")),
                }
            })
        })
        .collect();
    let outcomes: Vec<RaceOutcome> = handles
        .into_iter()
        .map(|handle| handle.join().expect("join"))
        .collect();
    let acquired: Vec<_> = outcomes
        .iter()
        .filter_map(|outcome| match outcome {
            RaceOutcome::Acquired { task, epoch } => Some((task.clone(), *epoch)),
            RaceOutcome::Waiting { .. } => None,
            RaceOutcome::Error(error) => panic!("race error: {error}"),
        })
        .collect();
    let waiting: Vec<_> = outcomes
        .iter()
        .filter_map(|outcome| match outcome {
            RaceOutcome::Waiting { task } => Some(task.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(acquired.len(), 1, "{outcomes:?}");
    assert_eq!(waiting.len(), 1, "{outcomes:?}");
    assert_eq!(acquired[0].1, 1);
    assert_ne!(acquired[0].0, waiting[0]);

    let db = open_db(&path, &clock);
    let rows = db
        .list_resource_leases(
            PROJECT,
            ResourceKind::ExternalApiTarget,
            "api.example.com:443",
        )
        .expect("race rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, ResourceLeaseState::Active);
    assert_eq!(rows[0].task_id, acquired[0].0);
    assert_eq!(rows[0].lease_epoch, 1);
    let winner = db.get_task(PROJECT, &acquired[0].0).expect("winner");
    assert_eq!(winner.status, TaskStatus::Running);
    assert_eq!(winner.version, 2);
    assert!(
        db.get_lease(PROJECT, &acquired[0].0)
            .expect("lease")
            .is_some()
    );
    let loser = db.get_task(PROJECT, &waiting[0]).expect("loser");
    assert_eq!(loser.status, TaskStatus::Waiting);
    assert_eq!(loser.wait_reason.as_deref(), Some("resource"));
    assert_eq!(loser.version, 3);
    assert!(db.get_lease(PROJECT, &waiting[0]).expect("lease").is_none());
}

#[test]
fn project_isolation_and_invalid_identities_fail_before_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("isolation.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    claim_tasks(&mut db, PROJECT, &[("a-task", "owner-a")], &clock);
    claim_tasks(&mut db, OTHER, &[("b-task", "owner-b")], &clock);
    let a_task = db.get_task(PROJECT, "a-task").expect("a task");
    let b_task = db.get_task(OTHER, "b-task").expect("b task");

    let a_acquired = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                "a-task",
                a_task.version,
                ResourceKind::Device,
                "shared-name",
                ResourceLeaseMode::Exclusive,
                60,
                10,
            ),
            LeaseProof {
                owner: "owner-a",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("project a acquire");
    assert_eq!(resource_label(&a_acquired), ("acquired", 1));
    let a_events_before = event_count(&db, PROJECT, "a-task");
    let b_acquired = db
        .acquire_resource_lease(
            &acquire_request(
                OTHER,
                "b-task",
                b_task.version,
                ResourceKind::Device,
                "shared-name",
                ResourceLeaseMode::Exclusive,
                60,
                10,
            ),
            LeaseProof {
                owner: "owner-b",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("project b acquire");
    assert_eq!(resource_label(&b_acquired), ("acquired", 1));
    assert_eq!(event_count(&db, PROJECT, "a-task"), a_events_before);
    let rows_a = db
        .list_resource_leases(PROJECT, ResourceKind::Device, "shared-name")
        .expect("list a");
    let rows_b = db
        .list_resource_leases(OTHER, ResourceKind::Device, "shared-name")
        .expect("list b");
    assert_eq!(rows_a.len(), 1);
    assert_eq!(rows_a[0].project_id, PROJECT);
    assert_eq!(rows_a[0].task_id, "a-task");
    assert_eq!(rows_b.len(), 1);
    assert_eq!(rows_b[0].project_id, OTHER);
    assert_eq!(rows_b[0].task_id, "b-task");
    assert!(
        db.list_resource_leases("project-c", ResourceKind::Device, "shared-name")
            .expect("list c")
            .is_empty()
    );
    // Project B events only carry project B.
    let events_b = match db.replay(OTHER, "b-task", None).expect("replay b") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("resync"),
    };
    assert!(events_b.iter().all(|event| event.project_id == OTHER));
    assert!(events_b.iter().any(|event| {
        event.event_type == EventType::ResourceLeaseChanged
            && event.payload["resource_name"] == "shared-name"
    }));

    // Invalid identities and oversized bounds fail closed before any write.
    let task_version = db.get_task(PROJECT, "a-task").expect("a").version;
    let events_before = event_count(&db, PROJECT, "a-task");
    let leases_before = raw_count(&path, "resource_leases");
    let oversized = "x".repeat(129);
    for name in [
        "",
        ".",
        "..",
        "path/to/device",
        "device name",
        "device\n",
        oversized.as_str(),
    ] {
        let outcome = db.acquire_resource_lease(
            &acquire_request(
                PROJECT,
                "a-task",
                task_version,
                ResourceKind::Device,
                name,
                ResourceLeaseMode::Exclusive,
                10,
                5,
            ),
            LeaseProof {
                owner: "owner-a",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        );
        assert_eq!(storage_label(outcome), "resource_identity");
    }
    for lease_seconds in [0, 3601] {
        let outcome = db.acquire_resource_lease(
            &acquire_request(
                PROJECT,
                "a-task",
                task_version,
                ResourceKind::Device,
                "printer-2",
                ResourceLeaseMode::Exclusive,
                lease_seconds,
                5,
            ),
            LeaseProof {
                owner: "owner-a",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        );
        assert_eq!(storage_label(outcome), "resource_lease_seconds");
    }
    for wait_retry in [0, 3601] {
        let outcome = db.acquire_resource_lease(
            &acquire_request(
                PROJECT,
                "a-task",
                task_version,
                ResourceKind::Device,
                "printer-2",
                ResourceLeaseMode::Exclusive,
                10,
                wait_retry,
            ),
            LeaseProof {
                owner: "owner-a",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        );
        assert_eq!(storage_label(outcome), "resource_wait_seconds");
    }
    assert!(matches!(
        ResourceKind::from_str("file"),
        Err(impkeeper_core::resource::UnknownResourceKind(_))
    ));
    assert_eq!(
        db.get_task(PROJECT, "a-task").expect("a").version,
        task_version
    );
    assert_eq!(event_count(&db, PROJECT, "a-task"), events_before);
    assert_eq!(raw_count(&path, "resource_leases"), leases_before);
    assert!(db.get_lease(PROJECT, "a-task").expect("lease").is_some());
}

struct SuccessThenFailRedactor {
    calls: AtomicUsize,
}

impl SuccessThenFailRedactor {
    fn new() -> Self {
        Self {
            calls: AtomicUsize::new(0),
        }
    }
}

impl PayloadRedactor for SuccessThenFailRedactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            Ok(value.clone())
        } else {
            Err(RedactionError::Failed)
        }
    }
}

#[test]
fn injected_redactor_failure_rolls_back_task_leases_and_events() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("rollback.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    claim_tasks(
        &mut db,
        PROJECT,
        &[(TASK_A, "owner-a"), (TASK_B, "owner-b")],
        &clock,
    );
    let task_a = db.get_task(PROJECT, TASK_A).expect("task-a");
    let task_b = db.get_task(PROJECT, TASK_B).expect("task-b");
    let events_a = event_count(&db, PROJECT, TASK_A);
    let failing = SuccessThenFailRedactor::new();

    // Success path: the identity precheck succeeds, then the acquired event
    // insertion fails after the lease row insert inside the transaction.
    let outcome = db.acquire_resource_lease(
        &acquire_request(
            PROJECT,
            TASK_A,
            task_a.version,
            ResourceKind::Device,
            DEVICE,
            ResourceLeaseMode::Exclusive,
            30,
            5,
        ),
        LeaseProof {
            owner: "owner-a",
            lease_epoch: 1,
        },
        &clock,
        &failing,
    );
    assert_eq!(storage_label(outcome), "redaction_failed");
    assert_eq!(event_count(&db, PROJECT, TASK_A), events_a);
    assert_eq!(raw_count(&path, "resource_leases"), 0);
    assert_eq!(db.get_task(PROJECT, TASK_A).expect("task-a").version, 2);
    assert!(db.get_lease(PROJECT, TASK_A).expect("lease a").is_some());

    // Seed one active lease with the empty redactor, then fail the waiting
    // transition on the contender: task state, task lease and events roll back.
    let acquired = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                TASK_A,
                task_a.version,
                ResourceKind::Device,
                DEVICE,
                ResourceLeaseMode::Exclusive,
                30,
                5,
            ),
            LeaseProof {
                owner: "owner-a",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("seed lease");
    assert_eq!(resource_label(&acquired), ("acquired", 1));
    let events_b = event_count(&db, PROJECT, TASK_B);
    let leases_before = raw_count(&path, "resource_leases");
    let failing_wait = SuccessThenFailRedactor::new();
    let outcome = db.acquire_resource_lease(
        &acquire_request(
            PROJECT,
            TASK_B,
            task_b.version,
            ResourceKind::Device,
            DEVICE,
            ResourceLeaseMode::Exclusive,
            30,
            5,
        ),
        LeaseProof {
            owner: "owner-b",
            lease_epoch: 1,
        },
        &clock,
        &failing_wait,
    );
    assert_eq!(storage_label(outcome), "redaction_failed");
    assert_eq!(event_count(&db, PROJECT, TASK_B), events_b);
    assert_eq!(raw_count(&path, "resource_leases"), leases_before);
    let task_b_after = db.get_task(PROJECT, TASK_B).expect("task-b after");
    assert_eq!(task_b_after.status, TaskStatus::Running);
    assert_eq!(task_b_after.version, 2);
    assert!(db.get_lease(PROJECT, TASK_B).expect("lease b").is_some());
}

#[test]
fn migration_0035_to_0036_preserves_rows_and_schema_guard_fails_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("upgrade.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    {
        let conn = Connection::open(&path).expect("raw schema 35");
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
        for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 35) {
            conn.execute_batch(migration.sql).expect("apply migration");
            conn.execute(
                "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![migration.version, migration.name, T],
            )
            .expect("record migration");
        }
    }
    let mut db = Database::open(&path).expect("open schema 35");
    assert_eq!(db.schema_version().expect("schema"), 35);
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
    let leases_before = raw_count(&path, "task_leases");

    // Before migration 0036 every new resource API fails closed.
    let refused = db.acquire_resource_lease(
        &acquire_request(
            PROJECT,
            "kept",
            task.version,
            ResourceKind::Device,
            DEVICE,
            ResourceLeaseMode::Exclusive,
            30,
            5,
        ),
        LeaseProof {
            owner: "owner",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(refused), RESOURCE_ARBITRATION_SCHEMA_REASON);
    let refused_list = db.list_resource_leases(PROJECT, ResourceKind::Device, DEVICE);
    assert_eq!(
        storage_label(refused_list),
        RESOURCE_ARBITRATION_SCHEMA_REASON
    );
    assert_eq!(raw_count(&path, "events"), events_before);
    assert_eq!(raw_count(&path, "task_leases"), leases_before);
    drop(db);

    let mut random = DeterministicRandom::new(7);
    let mut upgraded =
        Database::open_migrated(&path, &clock, &mut random).expect("upgrade to schema 39");
    assert_eq!(upgraded.schema_version().expect("schema"), 51);
    let kept = upgraded.get_task(PROJECT, "kept").expect("kept preserved");
    assert_eq!(kept.task_id, "kept");
    assert_eq!(kept.version, task.version);
    assert_eq!(raw_count(&path, "events"), events_before);
    assert_eq!(raw_count(&path, "task_leases"), leases_before);
    assert_eq!(raw_count(&path, "resource_leases"), 0);
    assert!(
        upgraded
            .list_resource_leases(PROJECT, ResourceKind::Device, DEVICE)
            .expect("list after upgrade")
            .is_empty()
    );

    // Explicit activation enables claiming and real acquisition after upgrade.
    support::activate_setup(&mut upgraded);
    let claimed = upgraded
        .claim_next_task(PROJECT, "owner", 60, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claimed.task.task_id, "kept");
    let task = upgraded.get_task(PROJECT, "kept").expect("kept");
    assert_eq!(task.version, claimed.task.version);
    let events_before_acquire = raw_count(&path, "events");
    let acquired = upgraded
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                "kept",
                task.version,
                ResourceKind::Device,
                DEVICE,
                ResourceLeaseMode::Exclusive,
                30,
                5,
            ),
            LeaseProof {
                owner: "owner",
                lease_epoch: claimed.lease.lease_epoch,
            },
            &clock,
            &redactor,
        )
        .expect("acquire after upgrade");
    assert_eq!(resource_label(&acquired), ("acquired", 1));
    assert_eq!(raw_count(&path, "events"), events_before_acquire + 1);
    assert_eq!(raw_count(&path, "resource_leases"), 1);

    // Drifted schema version fails closed.
    {
        let raw = Connection::open(&path).expect("raw drift");
        raw.execute(
            "UPDATE schema_migrations SET version = 52 WHERE version = 51",
            [],
        )
        .expect("drift version");
    }
    assert_eq!(
        storage_label(upgraded.list_resource_leases(PROJECT, ResourceKind::Device, DEVICE)),
        RESOURCE_ARBITRATION_SCHEMA_REASON
    );
    {
        let raw = Connection::open(&path).expect("raw restore");
        raw.execute(
            "UPDATE schema_migrations SET version = 50 WHERE version = 51",
            [],
        )
        .expect("restore version");
    }
    // Missing table fails closed.
    {
        let raw = Connection::open(&path).expect("raw drop");
        raw.execute_batch("DROP TABLE resource_leases;")
            .expect("drop table");
    }
    assert_eq!(
        storage_label(upgraded.list_resource_leases(PROJECT, ResourceKind::Device, DEVICE)),
        RESOURCE_ARBITRATION_SCHEMA_REASON
    );
    // Partial drifted table fails closed.
    {
        let raw = Connection::open(&path).expect("raw partial");
        raw.execute_batch("CREATE TABLE resource_leases (project_id TEXT);")
            .expect("partial table");
    }
    assert_eq!(
        storage_label(upgraded.list_resource_leases(PROJECT, ResourceKind::Device, DEVICE)),
        RESOURCE_ARBITRATION_SCHEMA_REASON
    );
    let acquire_refused = upgraded.acquire_resource_lease(
        &acquire_request(
            PROJECT,
            "kept",
            task.version,
            ResourceKind::Device,
            DEVICE,
            ResourceLeaseMode::Exclusive,
            30,
            5,
        ),
        LeaseProof {
            owner: "owner",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    );
    assert_eq!(
        storage_label(acquire_refused),
        RESOURCE_ARBITRATION_SCHEMA_REASON
    );
}

#[test]
fn resource_canary_fails_closed_and_never_reaches_stored_bytes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("canary.sqlite");
    let clock = FixedClock::new(T);
    let canary = "resource-canary-wp05-secret";
    let redactor = Redactor::new([canary]).expect("redactor");
    let mut db = open_db(&path, &clock);
    claim_tasks(&mut db, PROJECT, &[(TASK_A, "owner-a")], &clock);
    let task = db.get_task(PROJECT, TASK_A).expect("task-a");

    // A resource name containing the registered secret fails closed before
    // any write; the error label never contains the canary.
    let outcome = db.acquire_resource_lease(
        &acquire_request(
            PROJECT,
            TASK_A,
            task.version,
            ResourceKind::Account,
            canary,
            ResourceLeaseMode::Exclusive,
            30,
            5,
        ),
        LeaseProof {
            owner: "owner-a",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    );
    assert_eq!(storage_label(outcome), "resource_redaction");
    assert_eq!(raw_count(&path, "resource_leases"), 0);
    let oversized_canary = format!("{canary} path");
    let outcome = db.acquire_resource_lease(
        &acquire_request(
            PROJECT,
            TASK_A,
            task.version,
            ResourceKind::Account,
            &oversized_canary,
            ResourceLeaseMode::Exclusive,
            30,
            5,
        ),
        LeaseProof {
            owner: "owner-a",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    );
    let error = outcome.expect_err("invalid canary name");
    let label = storage_label::<()>(Err(error));
    assert_eq!(label, "resource_identity");
    assert!(!label.contains(canary));

    // A legitimate acquisition with the same redactor stays canary-free.
    let acquired = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                TASK_A,
                task.version,
                ResourceKind::Account,
                "account_42",
                ResourceLeaseMode::Exclusive,
                30,
                5,
            ),
            LeaseProof {
                owner: "owner-a",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("legitimate acquire");
    assert_eq!(resource_label(&acquired), ("acquired", 1));
    drop(db);
    let mut bytes = Vec::new();
    for entry in std::fs::read_dir(dir.path()).expect("dir") {
        let entry = entry.expect("entry");
        if entry.file_type().expect("type").is_file() {
            bytes.extend(std::fs::read(entry.path()).expect("read file"));
        }
    }
    assert!(
        !bytes
            .windows(canary.len())
            .any(|window| window == canary.as_bytes()),
        "canary leaked into stored database files"
    );
}

#[test]
fn waiting_expires_already_expired_held_leases_and_releases_live_ones() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("waiting_held.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    claim_tasks(
        &mut db,
        PROJECT,
        &[(TASK_A, "owner-a"), (TASK_B, "owner-b")],
        &clock,
    );
    let task_a = db.get_task(PROJECT, TASK_A).expect("task-a");
    let task_b = db.get_task(PROJECT, TASK_B).expect("task-b");

    let target = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                TASK_A,
                task_a.version,
                ResourceKind::Host,
                "web-1",
                ResourceLeaseMode::Exclusive,
                120,
                10,
            ),
            LeaseProof {
                owner: "owner-a",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("target host");
    assert_eq!(resource_label(&target), ("acquired", 1));

    let short = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                TASK_B,
                task_b.version,
                ResourceKind::BrowserProfile,
                "profile-1",
                ResourceLeaseMode::Exclusive,
                10,
                10,
            ),
            LeaseProof {
                owner: "owner-b",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("short profile");
    assert_eq!(resource_label(&short), ("acquired", 1));
    let live = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                TASK_B,
                task_b.version,
                ResourceKind::Account,
                "acct-1",
                ResourceLeaseMode::Shared,
                60,
                10,
            ),
            LeaseProof {
                owner: "owner-b",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("live account");
    assert_eq!(resource_label(&live), ("acquired", 1));

    clock.advance(20);
    let now = T + 20;
    let contended = db
        .acquire_resource_lease(
            &acquire_request(
                PROJECT,
                TASK_B,
                task_b.version,
                ResourceKind::Host,
                "web-1",
                ResourceLeaseMode::Exclusive,
                30,
                10,
            ),
            LeaseProof {
                owner: "owner-b",
                lease_epoch: 1,
            },
            &clock,
            &redactor,
        )
        .expect("contend on host");
    assert_eq!(resource_label(&contended), ("waiting", task_b.version + 1));

    let profile_rows = db
        .list_resource_leases(PROJECT, ResourceKind::BrowserProfile, "profile-1")
        .expect("profile rows");
    assert_eq!(profile_rows.len(), 1);
    assert_eq!(profile_rows[0].state, ResourceLeaseState::Expired);
    assert_eq!(profile_rows[0].ended_at, Some(now));
    let account_rows = db
        .list_resource_leases(PROJECT, ResourceKind::Account, "acct-1")
        .expect("account rows");
    assert_eq!(account_rows.len(), 1);
    assert_eq!(account_rows[0].state, ResourceLeaseState::Released);
    assert_eq!(account_rows[0].ended_at, Some(now));

    let events = match db.replay(PROJECT, TASK_B, None).expect("replay b") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("resync"),
    };
    let actions: Vec<String> = events
        .iter()
        .filter(|event| event.event_type == EventType::ResourceLeaseChanged)
        .map(|event| {
            event.payload["action"]
                .as_str()
                .expect("action")
                .to_string()
        })
        .collect();
    assert_eq!(actions, vec!["acquired", "acquired", "released", "expired"]);
}

#[test]
fn tampered_stored_task_id_fails_closed_on_list() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("tampered_task.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    claim_tasks(&mut db, PROJECT, &[(TASK_A, "owner-a")], &clock);
    let task_a = db.get_task(PROJECT, TASK_A).expect("task-a");
    db.acquire_resource_lease(
        &acquire_request(
            PROJECT,
            TASK_A,
            task_a.version,
            ResourceKind::Device,
            DEVICE,
            ResourceLeaseMode::Exclusive,
            30,
            10,
        ),
        LeaseProof {
            owner: "owner-a",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    )
    .expect("acquire");

    {
        let raw = Connection::open(&path).expect("raw sqlite");
        raw.execute(
            "UPDATE resource_leases SET task_id = 'bad task!' WHERE project_id = ?1",
            rusqlite::params![PROJECT],
        )
        .expect("tamper task id");
    }
    let refused = db.list_resource_leases(PROJECT, ResourceKind::Device, DEVICE);
    match refused {
        Err(StorageError::InvalidStoredValue(label)) => assert_eq!(label, "resource_task_id"),
        other => panic!("expected invalid stored task id, got {other:?}"),
    }
}

#[test]
fn tampered_stored_resource_name_fails_closed_on_task_lease_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("tampered_name.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    claim_tasks(
        &mut db,
        PROJECT,
        &[(TASK_A, "owner-a"), (TASK_B, "owner-b")],
        &clock,
    );
    let task_a = db.get_task(PROJECT, TASK_A).expect("task-a");
    let task_b = db.get_task(PROJECT, TASK_B).expect("task-b");
    db.acquire_resource_lease(
        &acquire_request(
            PROJECT,
            TASK_A,
            task_a.version,
            ResourceKind::Host,
            "web-1",
            ResourceLeaseMode::Exclusive,
            120,
            10,
        ),
        LeaseProof {
            owner: "owner-a",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    )
    .expect("target host");
    db.acquire_resource_lease(
        &acquire_request(
            PROJECT,
            TASK_B,
            task_b.version,
            ResourceKind::BrowserProfile,
            "profile-1",
            ResourceLeaseMode::Exclusive,
            60,
            10,
        ),
        LeaseProof {
            owner: "owner-b",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    )
    .expect("profile lease");

    {
        let raw = Connection::open(&path).expect("raw sqlite");
        raw.execute(
            "UPDATE resource_leases SET resource_name = '../escape' WHERE project_id = ?1 AND task_id = ?2",
            rusqlite::params![PROJECT, TASK_B],
        )
        .expect("tamper resource name");
    }
    let before_task = db.get_task(PROJECT, TASK_B).expect("task-b");
    let before_events = event_count(&db, PROJECT, TASK_B);
    let refused = db.acquire_resource_lease(
        &acquire_request(
            PROJECT,
            TASK_B,
            before_task.version,
            ResourceKind::Host,
            "web-1",
            ResourceLeaseMode::Exclusive,
            30,
            10,
        ),
        LeaseProof {
            owner: "owner-b",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    );
    match refused {
        Err(StorageError::InvalidStoredValue(label)) => assert_eq!(label, "resource_name"),
        other => panic!("expected invalid stored resource name, got {other:?}"),
    }
    let after_task = db.get_task(PROJECT, TASK_B).expect("task-b");
    assert_eq!(after_task.status, before_task.status);
    assert_eq!(after_task.version, before_task.version);
    assert_eq!(event_count(&db, PROJECT, TASK_B), before_events);
}

#[test]
fn tampered_stored_project_id_fails_closed_on_list() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("tampered_project.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut db = open_db(&path, &clock);
    claim_tasks(&mut db, PROJECT, &[(TASK_A, "owner-a")], &clock);
    let task_a = db.get_task(PROJECT, TASK_A).expect("task-a");
    db.acquire_resource_lease(
        &acquire_request(
            PROJECT,
            TASK_A,
            task_a.version,
            ResourceKind::Device,
            DEVICE,
            ResourceLeaseMode::Exclusive,
            30,
            10,
        ),
        LeaseProof {
            owner: "owner-a",
            lease_epoch: 1,
        },
        &clock,
        &redactor,
    )
    .expect("acquire");

    {
        // A tampered row whose stored `project_id` is the invalid token
        // "project-a " (trailing space) but still matches the project-scoped
        // list query: the rebuilt ledger column uses the RTRIM collation so
        // SQLite compares "project-a " equal to the valid request "project-a".
        // `parse_lease_row` must reject the stored token before returning it.
        let raw = Connection::open(&path).expect("raw sqlite");
        raw.execute_batch(
            "DROP TABLE resource_leases;
             CREATE TABLE resource_leases (
                 project_id TEXT NOT NULL COLLATE RTRIM,
                 resource_kind TEXT NOT NULL,
                 resource_name TEXT NOT NULL,
                 lease_epoch INTEGER NOT NULL,
                 task_id TEXT NOT NULL,
                 task_lease_epoch INTEGER NOT NULL,
                 mode TEXT NOT NULL,
                 state TEXT NOT NULL,
                 acquired_at INTEGER NOT NULL,
                 heartbeat_at INTEGER NOT NULL,
                 expires_at INTEGER NOT NULL,
                 ended_at INTEGER
             );",
        )
        .expect("rebuild tampered ledger");
        raw.execute(
            "INSERT INTO resource_leases
                (project_id, resource_kind, resource_name, lease_epoch, task_id,
                 task_lease_epoch, mode, state, acquired_at, heartbeat_at, expires_at, ended_at)
             VALUES (?1, 'device', ?2, 1, ?3, 1, 'exclusive', 'active', ?4, ?4, ?5, NULL)",
            rusqlite::params!["project-a ", DEVICE, TASK_A, T, T + 30],
        )
        .expect("insert tampered project id");
    }
    let refused = db.list_resource_leases(PROJECT, ResourceKind::Device, DEVICE);
    match refused {
        Err(StorageError::InvalidStoredValue(label)) => assert_eq!(label, "resource_project_id"),
        other => panic!("expected invalid stored project id, got {other:?}"),
    }
}
