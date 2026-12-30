//! Fixture-backed orchestrator integration tests for named-resource fenced
//! leases and the visible `resource` wait (orchestrator contract 39, schema 36,
//! ADR 0149).

mod support;
use std::collections::HashMap;
use std::path::Path;

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::event::EventType;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{TaskStatus, WaitReason};
use impkeeper_orchestrator::{Orchestrator, TaskRevalidation};
use impkeeper_storage::{
    EffectReceiver, LeaseProof, ReadBack, ReceiverError, ReplayOutcome, ResourceAcquireOutcome,
    ResourceAcquireRequest, ResourceKind, ResourceLeaseMode, ResourceLeaseState,
    ResourceReleaseRequest, ResourceRenewRequest,
};
use serde_json::{Value, json};

const PROJECT: &str = "project-a";
const TASK_A: &str = "task-a";
const TASK_B: &str = "task-b";
const DEVICE: &str = "device-1";
const T: i64 = 1_767_225_600;

fn open_orchestrator(path: &Path, clock: &dyn Clock) -> Orchestrator {
    let mut random = DeterministicRandom::new(7);
    let mut orch = Orchestrator::open(path, clock, &mut random).expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

struct NoopReceiver;

impl EffectReceiver for NoopReceiver {
    fn dispatch(
        &mut self,
        _idem_key: &str,
        _effect_id: &str,
        _payload_json: &str,
    ) -> Result<Value, ReceiverError> {
        Err(ReceiverError::Rejected("no_dispatch".to_string()))
    }

    fn read_back(&self, _idem_key: &str) -> ReadBack {
        ReadBack::Unavailable
    }
}

fn events(orch: &Orchestrator, task: &str) -> Vec<impkeeper_core::event::EventEnvelope> {
    match orch.database().replay(PROJECT, task, None).expect("replay") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

#[test]
fn resource_wait_is_visible_and_recovers_to_retry_after_holder_expiry() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("resource-integration.sqlite");
    let clock = FixedClock::new(T);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&path, &clock);
    orch.database_mut()
        .create_task(PROJECT, TASK_A, &clock, &redactor)
        .expect("create a");
    orch.database_mut()
        .create_task(PROJECT, TASK_B, &clock, &redactor)
        .expect("create b");
    let claim_a = orch
        .claim_next(PROJECT, "owner-a", 120, &clock, &redactor)
        .expect("claim")
        .expect("claimed a");
    let claim_b = orch
        .claim_next(PROJECT, "owner-b", 120, &clock, &redactor)
        .expect("claim")
        .expect("claimed b");
    assert_eq!(claim_a.task.task_id, TASK_A);
    assert_eq!(claim_b.task.task_id, TASK_B);
    // Retain a checkpoint for the waiter so ordinary waiting requeue applies.
    orch.database_mut()
        .save_checkpoint(
            PROJECT,
            TASK_B,
            0,
            &json!({"step": 0, "goal": "resource wait fixture"}),
            &clock,
            &redactor,
        )
        .expect("waiter checkpoint");
    let task_a = orch.database().get_task(PROJECT, TASK_A).expect("task-a");
    let task_b = orch.database().get_task(PROJECT, TASK_B).expect("task-b");

    let acquired = orch
        .acquire_resource_lease(
            &ResourceAcquireRequest {
                project_id: PROJECT,
                task_id: TASK_A,
                expected_version: task_a.version,
                kind: ResourceKind::Device,
                name: DEVICE,
                mode: ResourceLeaseMode::Exclusive,
                lease_seconds: 30,
                wait_retry_seconds: 5,
            },
            LeaseProof {
                owner: "owner-a",
                lease_epoch: claim_a.lease.lease_epoch,
            },
            &clock,
            &redactor,
        )
        .expect("acquire a");
    let ResourceAcquireOutcome::Acquired { lease, .. } = acquired else {
        panic!("expected acquired");
    };
    assert_eq!(lease.lease_epoch, 1);

    let waiting = orch
        .acquire_resource_lease(
            &ResourceAcquireRequest {
                project_id: PROJECT,
                task_id: TASK_B,
                expected_version: task_b.version,
                kind: ResourceKind::Device,
                name: DEVICE,
                mode: ResourceLeaseMode::Exclusive,
                lease_seconds: 30,
                wait_retry_seconds: 5,
            },
            LeaseProof {
                owner: "owner-b",
                lease_epoch: claim_b.lease.lease_epoch,
            },
            &clock,
            &redactor,
        )
        .expect("contention b");
    let ResourceAcquireOutcome::Waiting {
        task: waiting_task,
        next_eligible_at,
        holder_count,
    } = waiting
    else {
        panic!("expected waiting");
    };
    assert_eq!(waiting_task.status, TaskStatus::Waiting);
    assert_eq!(waiting_task.wait_reason.as_deref(), Some("resource"));
    assert_eq!(next_eligible_at, T + 5);
    assert_eq!(holder_count, 1);
    assert_eq!(
        waiting_task
            .status
            .boundary_label(Some(WaitReason::Resource)),
        "waitingForResource"
    );
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK_B)
            .expect("lease b")
            .is_none()
    );
    let first = orch.database().get_task(PROJECT, TASK_A).expect("task-a");
    assert_eq!(first.status, TaskStatus::Running);
    assert_eq!(first.version, task_a.version);
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK_A)
            .expect("lease a")
            .is_some()
    );

    // Hand-checked event ordering for the waiter and the holder.
    let events_b = events(&orch, TASK_B);
    let last_b = events_b.last().expect("waiter event");
    assert_eq!(last_b.event_type, EventType::TaskStatusChanged);
    assert_eq!(last_b.payload["from"], "running");
    assert_eq!(last_b.payload["to"], "waiting");
    assert_eq!(last_b.payload["reason"], "resource");
    assert_eq!(last_b.payload["resume_policy"], "auto");
    assert_eq!(last_b.payload["resource_kind"], "device");
    assert_eq!(last_b.payload["resource_name"], DEVICE);
    let events_a = events(&orch, TASK_A);
    let resource_events_a: Vec<_> = events_a
        .iter()
        .filter(|event| event.event_type == EventType::ResourceLeaseChanged)
        .collect();
    assert_eq!(resource_events_a.len(), 1);
    assert_eq!(resource_events_a[0].payload["action"], "acquired");
    assert_eq!(resource_events_a[0].payload["lease_epoch"], 1);
    assert_eq!(resource_events_a[0].payload["task_lease_epoch"], 1);

    // Before the due time recovery reports the waiter as not due and leaves
    // it untouched.
    let mut receiver = NoopReceiver;
    let mut checks = HashMap::new();
    checks.insert(TASK_B.to_string(), TaskRevalidation::all_clear());
    clock.set(T + 4);
    let report = orch
        .recover(PROJECT, &mut receiver, &checks, None, &clock, &redactor)
        .expect("recover not due");
    assert_eq!(report.resumed.len(), 0);
    let blocked_b = report
        .blocked
        .iter()
        .find(|entry| entry.task_id == TASK_B)
        .expect("waiter not due entry");
    assert_eq!(blocked_b.status, TaskStatus::Waiting);
    assert_eq!(blocked_b.reason, "waiting_not_due");
    let blocked_a = report
        .blocked
        .iter()
        .find(|entry| entry.task_id == TASK_A)
        .expect("holder lease active entry");
    assert_eq!(blocked_a.reason, "lease_active");
    let still_waiting = orch.database().get_task(PROJECT, TASK_B).expect("task-b");
    assert_eq!(still_waiting.status, TaskStatus::Waiting);
    assert_eq!(still_waiting.version, waiting_task.version);

    // After due time and holder expiry, recovery requeues the waiter, claim
    // re-leases it and its retry acquisition expires the old lease and takes
    // the next epoch.
    clock.set(T + 31);
    let report = orch
        .recover(PROJECT, &mut receiver, &checks, None, &clock, &redactor)
        .expect("recover due");
    assert_eq!(report.resumed.len(), 1);
    assert_eq!(report.resumed[0].task_id, TASK_B);
    assert_eq!(report.resumed[0].status, TaskStatus::Queued);
    assert_eq!(report.resumed[0].reason, "waiting_due");
    assert!(report.blocked.iter().all(|entry| entry.task_id == TASK_A));
    assert_eq!(report.blocked.len(), 1);
    assert_eq!(report.blocked[0].reason, "lease_active");
    let queued_b = orch.database().get_task(PROJECT, TASK_B).expect("queued b");
    assert_eq!(queued_b.status, TaskStatus::Queued);
    assert_eq!(queued_b.wait_reason, None);
    assert_eq!(queued_b.next_eligible_at, None);
    let claimed_b = orch
        .claim_next(PROJECT, "owner-b", 120, &clock, &redactor)
        .expect("claim retry")
        .expect("claimed retry");
    assert_eq!(claimed_b.task.task_id, TASK_B);
    assert_eq!(claimed_b.lease.lease_epoch, 2);
    let queued_b = orch.database().get_task(PROJECT, TASK_B).expect("queued b");
    let retried = orch
        .acquire_resource_lease(
            &ResourceAcquireRequest {
                project_id: PROJECT,
                task_id: TASK_B,
                expected_version: queued_b.version,
                kind: ResourceKind::Device,
                name: DEVICE,
                mode: ResourceLeaseMode::Exclusive,
                lease_seconds: 30,
                wait_retry_seconds: 5,
            },
            LeaseProof {
                owner: "owner-b",
                lease_epoch: claimed_b.lease.lease_epoch,
            },
            &clock,
            &redactor,
        )
        .expect("retry acquire");
    let ResourceAcquireOutcome::Acquired { lease, .. } = retried else {
        panic!("expected acquired");
    };
    assert_eq!(lease.lease_epoch, 2);
    assert_eq!(lease.task_lease_epoch, 2);
    assert_eq!(lease.expires_at, T + 61);
    let rows = orch
        .list_resource_leases(PROJECT, ResourceKind::Device, DEVICE)
        .expect("list");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].lease_epoch, 1);
    assert_eq!(rows[0].state, ResourceLeaseState::Expired);
    assert_eq!(rows[0].ended_at, Some(T + 31));
    assert_eq!(rows[1].lease_epoch, 2);
    assert_eq!(rows[1].state, ResourceLeaseState::Active);
    let events_a = events(&orch, TASK_A);
    let events_b = events(&orch, TASK_B);
    let expiry_event = events_a
        .iter()
        .find(|event| {
            event.event_type == EventType::ResourceLeaseChanged
                && event.payload["action"] == "expired"
        })
        .expect("expiry event");
    let acquire_event = events_b
        .iter()
        .find(|event| {
            event.event_type == EventType::ResourceLeaseChanged
                && event.payload["action"] == "acquired"
        })
        .expect("retry acquire event");
    assert!(
        expiry_event.seq < acquire_event.seq,
        "holder expiry must precede retry acquisition"
    );
    assert_eq!(expiry_event.payload["lease_epoch"], 1);
    assert_eq!(acquire_event.payload["lease_epoch"], 2);

    // Renew and release through the orchestrator wrappers; release leaves the
    // task running and version unchanged.
    clock.set(T + 35);
    let version_before = orch
        .database()
        .get_task(PROJECT, TASK_B)
        .expect("b")
        .version;
    let renewed = orch
        .renew_resource_lease(
            &ResourceRenewRequest {
                project_id: PROJECT,
                task_id: TASK_B,
                kind: ResourceKind::Device,
                name: DEVICE,
                lease_epoch: 2,
                lease_seconds: 25,
            },
            LeaseProof {
                owner: "owner-b",
                lease_epoch: 2,
            },
            &clock,
            &redactor,
        )
        .expect("renew");
    assert_eq!(renewed.heartbeat_at, T + 35);
    assert_eq!(renewed.expires_at, T + 60);
    clock.set(T + 40);
    let released = orch
        .release_resource_lease(
            &ResourceReleaseRequest {
                project_id: PROJECT,
                task_id: TASK_B,
                kind: ResourceKind::Device,
                name: DEVICE,
                lease_epoch: 2,
            },
            LeaseProof {
                owner: "owner-b",
                lease_epoch: 2,
            },
            &clock,
            &redactor,
        )
        .expect("release");
    assert_eq!(released.state, ResourceLeaseState::Released);
    assert_eq!(released.ended_at, Some(T + 40));
    assert_eq!(
        orch.database()
            .get_task(PROJECT, TASK_B)
            .expect("b")
            .version,
        version_before
    );

    // Stale/fixed labels cross the orchestrator boundary through label().
    let released_again = orch.renew_resource_lease(
        &ResourceRenewRequest {
            project_id: PROJECT,
            task_id: TASK_B,
            kind: ResourceKind::Device,
            name: DEVICE,
            lease_epoch: 2,
            lease_seconds: 20,
        },
        LeaseProof {
            owner: "owner-b",
            lease_epoch: 2,
        },
        &clock,
        &redactor,
    );
    assert_eq!(
        released_again.expect_err("released renew").label(),
        "resource_lease_stale"
    );
    let invalid = orch.acquire_resource_lease(
        &ResourceAcquireRequest {
            project_id: PROJECT,
            task_id: TASK_B,
            expected_version: version_before,
            kind: ResourceKind::Device,
            name: "../file",
            mode: ResourceLeaseMode::Exclusive,
            lease_seconds: 10,
            wait_retry_seconds: 5,
        },
        LeaseProof {
            owner: "owner-b",
            lease_epoch: 2,
        },
        &clock,
        &redactor,
    );
    assert_eq!(
        invalid.expect_err("invalid identity").label(),
        "resource_identity"
    );

    // Reopen the database and verify the durable ledger, task states and wait
    // event survive.
    drop(orch);
    let orch = open_orchestrator(&path, &clock);
    let rows = orch
        .list_resource_leases(PROJECT, ResourceKind::Device, DEVICE)
        .expect("reopen list");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].state, ResourceLeaseState::Expired);
    assert_eq!(rows[1].state, ResourceLeaseState::Released);
    assert_eq!(rows[1].ended_at, Some(T + 40));
    let a_after = orch.database().get_task(PROJECT, TASK_A).expect("a");
    assert_eq!(a_after.status, TaskStatus::Running);
    let b_after = orch.database().get_task(PROJECT, TASK_B).expect("b");
    assert_eq!(b_after.status, TaskStatus::Running);
    assert_eq!(b_after.version, version_before);
    assert!(events(&orch, TASK_B).iter().any(|event| {
        event.event_type == EventType::TaskStatusChanged && event.payload["reason"] == "resource"
    }));
}
