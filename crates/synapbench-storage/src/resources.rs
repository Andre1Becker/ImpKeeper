//! Fenced leases on named project resources: durable exclusive/shared lease
//! rows with monotone epochs, deterministic expiry on the injected clock,
//! project isolation and a visible persisted resource wait.

use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use synapbench_core::DB_SCHEMA_VERSION;
use synapbench_core::clock::Clock;
use synapbench_core::event::EventType;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_core::resource::{
    MAX_RESOURCE_LEASE_LIST, MAX_RESOURCE_LEASE_SECONDS, MAX_RESOURCE_WAIT_SECONDS,
    MIN_RESOURCE_LEASE_SECONDS, ResourceKind, ResourceLeaseMode, ResourceLeaseState,
    is_valid_resource_name,
};
use synapbench_core::task::{ResumePolicy, TaskStatus};

use crate::db::{Database, Task, insert_event_tx, load_task};
use crate::error::StorageError;
use crate::orchestrator::{
    LeaseProof, column_exists, load_lease_tx, table_exists, validate_owner, validate_token,
};

pub const RESOURCE_ARBITRATION_SCHEMA_REASON: &str = "resource_arbitration_schema";
const RESOURCE_LEASE_COLUMNS: [&str; 12] = [
    "project_id",
    "resource_kind",
    "resource_name",
    "lease_epoch",
    "task_id",
    "task_lease_epoch",
    "mode",
    "state",
    "acquired_at",
    "heartbeat_at",
    "expires_at",
    "ended_at",
];
const RESOURCE_WAIT_REASON: &str = "resource";
const RESOURCE_LEASE_QUERY: &str = "SELECT project_id, resource_kind, resource_name, \
     lease_epoch, task_id, task_lease_epoch, mode, state, acquired_at, heartbeat_at, \
     expires_at, ended_at FROM resource_leases";

#[derive(Debug, Clone, Copy)]
pub struct ResourceAcquireRequest<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_version: u32,
    pub kind: ResourceKind,
    pub name: &'a str,
    pub mode: ResourceLeaseMode,
    pub lease_seconds: u32,
    pub wait_retry_seconds: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct ResourceRenewRequest<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub kind: ResourceKind,
    pub name: &'a str,
    pub lease_epoch: u32,
    pub lease_seconds: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct ResourceReleaseRequest<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub kind: ResourceKind,
    pub name: &'a str,
    pub lease_epoch: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceLease {
    pub project_id: String,
    pub resource_kind: ResourceKind,
    pub resource_name: String,
    pub lease_epoch: u32,
    pub task_id: String,
    pub task_lease_epoch: u32,
    pub mode: ResourceLeaseMode,
    pub state: ResourceLeaseState,
    pub acquired_at: i64,
    pub heartbeat_at: i64,
    pub expires_at: i64,
    pub ended_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ResourceAcquireOutcome {
    Acquired {
        lease: ResourceLease,
        task: Task,
    },
    Waiting {
        task: Task,
        next_eligible_at: i64,
        holder_count: u32,
    },
}

type LeaseRow = (
    String,
    String,
    String,
    i64,
    String,
    i64,
    String,
    String,
    i64,
    i64,
    i64,
    Option<i64>,
);

fn require_resource_schema(conn: &Connection) -> Result<(), StorageError> {
    if !table_exists(conn, "schema_migrations")? {
        return Err(StorageError::Resource(RESOURCE_ARBITRATION_SCHEMA_REASON));
    }
    let version: Option<i64> =
        conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get(0)
        })?;
    if version != Some(i64::from(DB_SCHEMA_VERSION)) {
        return Err(StorageError::Resource(RESOURCE_ARBITRATION_SCHEMA_REASON));
    }
    if !table_exists(conn, "resource_leases")? {
        return Err(StorageError::Resource(RESOURCE_ARBITRATION_SCHEMA_REASON));
    }
    for column in RESOURCE_LEASE_COLUMNS {
        if !column_exists(conn, "resource_leases", column)? {
            return Err(StorageError::Resource(RESOURCE_ARBITRATION_SCHEMA_REASON));
        }
    }
    Ok(())
}

fn validate_identity(name: &str) -> Result<(), StorageError> {
    if !is_valid_resource_name(name) {
        return Err(StorageError::Resource("resource_identity"));
    }
    Ok(())
}

fn validate_lease_seconds(lease_seconds: u32) -> Result<(), StorageError> {
    if !(MIN_RESOURCE_LEASE_SECONDS..=MAX_RESOURCE_LEASE_SECONDS).contains(&lease_seconds) {
        return Err(StorageError::Resource("resource_lease_seconds"));
    }
    Ok(())
}

fn validate_wait_seconds(wait_retry_seconds: u32) -> Result<(), StorageError> {
    if wait_retry_seconds == 0 || wait_retry_seconds > MAX_RESOURCE_WAIT_SECONDS {
        return Err(StorageError::Resource("resource_wait_seconds"));
    }
    Ok(())
}

fn ensure_identity_unredacted(
    redactor: &dyn PayloadRedactor,
    kind: ResourceKind,
    name: &str,
) -> Result<(), StorageError> {
    let original = json!({
        "resource_kind": kind.as_str(),
        "resource_name": name,
    });
    if redactor.redact(&original)? != original {
        return Err(StorageError::Resource("resource_redaction"));
    }
    Ok(())
}

fn map_lease_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<LeaseRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
        row.get(10)?,
        row.get(11)?,
    ))
}

fn parse_lease_row(row: LeaseRow) -> Result<ResourceLease, StorageError> {
    let (
        project_id,
        resource_kind,
        resource_name,
        lease_epoch,
        task_id,
        task_lease_epoch,
        mode,
        state,
        acquired_at,
        heartbeat_at,
        expires_at,
        ended_at,
    ) = row;
    if validate_token("project_id", &project_id).is_err() {
        return Err(StorageError::InvalidStoredValue(
            "resource_project_id".into(),
        ));
    }
    if !is_valid_resource_name(&resource_name) {
        return Err(StorageError::InvalidStoredValue("resource_name".into()));
    }
    if validate_token("task_id", &task_id).is_err() {
        return Err(StorageError::InvalidStoredValue("resource_task_id".into()));
    }
    let resource_kind = ResourceKind::from_str(&resource_kind)
        .map_err(|_| StorageError::InvalidStoredValue("resource_kind".into()))?;
    let lease_epoch = u32::try_from(lease_epoch)
        .map_err(|_| StorageError::InvalidStoredValue("resource_lease_epoch".into()))?;
    let task_lease_epoch = u32::try_from(task_lease_epoch)
        .map_err(|_| StorageError::InvalidStoredValue("resource_task_lease_epoch".into()))?;
    let mode = ResourceLeaseMode::from_str(&mode)
        .map_err(|_| StorageError::InvalidStoredValue("resource_lease_mode".into()))?;
    let state = ResourceLeaseState::from_str(&state)
        .map_err(|_| StorageError::InvalidStoredValue("resource_lease_state".into()))?;
    Ok(ResourceLease {
        project_id,
        resource_kind,
        resource_name,
        lease_epoch,
        task_id,
        task_lease_epoch,
        mode,
        state,
        acquired_at,
        heartbeat_at,
        expires_at,
        ended_at,
    })
}

fn load_active_leases_tx(
    conn: &Connection,
    project_id: &str,
    kind: ResourceKind,
    name: &str,
) -> Result<Vec<ResourceLease>, StorageError> {
    let query = format!(
        "{RESOURCE_LEASE_QUERY} WHERE project_id = ?1 AND resource_kind = ?2 \
         AND resource_name = ?3 AND state = 'active' ORDER BY lease_epoch ASC"
    );
    let mut stmt = conn.prepare(&query)?;
    let rows = stmt.query_map(params![project_id, kind.as_str(), name], map_lease_row)?;
    let mut leases = Vec::new();
    for row in rows {
        leases.push(parse_lease_row(row?)?);
    }
    Ok(leases)
}

fn load_task_active_leases_tx(
    conn: &Connection,
    project_id: &str,
    task_id: &str,
) -> Result<Vec<ResourceLease>, StorageError> {
    let query = format!(
        "{RESOURCE_LEASE_QUERY} WHERE project_id = ?1 AND task_id = ?2 \
         AND state = 'active' ORDER BY resource_kind ASC, resource_name ASC, lease_epoch ASC"
    );
    let mut stmt = conn.prepare(&query)?;
    let rows = stmt.query_map(params![project_id, task_id], map_lease_row)?;
    let mut leases = Vec::new();
    for row in rows {
        leases.push(parse_lease_row(row?)?);
    }
    Ok(leases)
}

fn load_lease_by_epoch_tx(
    conn: &Connection,
    project_id: &str,
    kind: ResourceKind,
    name: &str,
    lease_epoch: u32,
) -> Result<Option<ResourceLease>, StorageError> {
    let query = format!(
        "{RESOURCE_LEASE_QUERY} WHERE project_id = ?1 AND resource_kind = ?2 \
         AND resource_name = ?3 AND lease_epoch = ?4"
    );
    let row = conn
        .query_row(
            &query,
            params![project_id, kind.as_str(), name, i64::from(lease_epoch)],
            map_lease_row,
        )
        .optional()?;
    row.map(parse_lease_row).transpose()
}

fn require_task_lease_proof(
    conn: &Connection,
    task_id: &str,
    proof: LeaseProof<'_>,
    now: i64,
) -> Result<(), StorageError> {
    let lease = load_lease_tx(conn, task_id)?.ok_or_else(|| StorageError::LeaseNotFound {
        task_id: task_id.to_string(),
    })?;
    if lease.owner != proof.owner || lease.lease_epoch != proof.lease_epoch {
        return Err(StorageError::StaleLease {
            task_id: task_id.to_string(),
        });
    }
    if now >= lease.expires_at {
        return Err(StorageError::LeaseExpired {
            task_id: task_id.to_string(),
        });
    }
    Ok(())
}

fn append_resource_event(
    tx: &Transaction<'_>,
    project_id: &str,
    task_id: &str,
    state_version: u32,
    payload: serde_json::Value,
    now: i64,
    redactor: &dyn PayloadRedactor,
) -> Result<(), StorageError> {
    insert_event_tx(
        tx,
        project_id,
        task_id,
        EventType::ResourceLeaseChanged,
        payload,
        state_version,
        now,
        redactor,
    )?;
    Ok(())
}

fn invalid_transition(task: &Task, to: &str) -> StorageError {
    StorageError::InvalidTaskTransition {
        task_id: task.task_id.clone(),
        from: task.status.as_str().to_string(),
        to: to.to_string(),
    }
}

impl Database {
    /// Acquires a fenced exclusive or shared lease on a named project
    /// resource. On compatibility conflict the task does not proceed: it is
    /// persisted `waiting` with `wait_reason = resource`, `resume_policy =
    /// auto` and `next_eligible_at = now + wait_retry_seconds`; its task lease
    /// is released and its other active resource leases are marked `expired`
    /// when already past expiry (with an `expired` event) or released
    /// otherwise (with a `released` event) in the same transaction.
    pub fn acquire_resource_lease(
        &mut self,
        request: &ResourceAcquireRequest<'_>,
        proof: LeaseProof<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ResourceAcquireOutcome, StorageError> {
        require_resource_schema(&self.conn)?;
        validate_token("project_id", request.project_id)?;
        validate_token("task_id", request.task_id)?;
        validate_owner(proof.owner)?;
        validate_identity(request.name)?;
        validate_lease_seconds(request.lease_seconds)?;
        validate_wait_seconds(request.wait_retry_seconds)?;
        ensure_identity_unredacted(redactor, request.kind, request.name)?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::emergency_stop::require_emergency_not_active(&tx)?;
        let now = clock.now_unix_seconds();
        let task = load_task(&tx, request.project_id, request.task_id)?;
        if task.version != request.expected_version {
            return Err(StorageError::VersionConflict {
                task_id: task.task_id.clone(),
                expected: request.expected_version,
                found: task.version,
            });
        }
        if !task.status.requires_lease() {
            return Err(invalid_transition(&task, "resource_lease"));
        }
        require_task_lease_proof(&tx, request.task_id, proof, now)?;

        let existing = load_active_leases_tx(&tx, request.project_id, request.kind, request.name)?;
        let mut active = Vec::new();
        for lease in existing {
            if lease.expires_at <= now {
                tx.execute(
                    "UPDATE resource_leases
                     SET state = 'expired', ended_at = ?1
                     WHERE project_id = ?2 AND resource_kind = ?3
                       AND resource_name = ?4 AND lease_epoch = ?5",
                    params![
                        now,
                        request.project_id,
                        request.kind.as_str(),
                        request.name,
                        i64::from(lease.lease_epoch)
                    ],
                )?;
                let holder = load_task(&tx, request.project_id, &lease.task_id)?;
                append_resource_event(
                    &tx,
                    request.project_id,
                    &lease.task_id,
                    holder.version,
                    json!({
                        "action": "expired",
                        "resource_kind": request.kind.as_str(),
                        "resource_name": request.name,
                        "mode": lease.mode.as_str(),
                        "lease_epoch": lease.lease_epoch,
                        "task_lease_epoch": lease.task_lease_epoch,
                        "expires_at": lease.expires_at
                    }),
                    now,
                    redactor,
                )?;
            } else {
                active.push(lease);
            }
        }
        if active.iter().any(|lease| lease.task_id == request.task_id) {
            return Err(StorageError::Resource("resource_lease_exists"));
        }
        let conflict = active.iter().any(|lease| match request.mode {
            ResourceLeaseMode::Exclusive => true,
            ResourceLeaseMode::Shared => lease.mode == ResourceLeaseMode::Exclusive,
        });
        if conflict {
            crate::drift::require_stagnation_clear(&tx, &task)?;
            let new_version = task.version + 1;
            let next_eligible_at = now
                .checked_add(i64::from(request.wait_retry_seconds))
                .ok_or(StorageError::Resource("resource_wait_seconds"))?;
            tx.execute(
                "UPDATE tasks
                 SET status = 'waiting', wait_reason = ?1, resume_policy = ?2,
                     next_eligible_at = ?3, version = ?4, updated_at = ?5
                 WHERE task_id = ?6",
                params![
                    RESOURCE_WAIT_REASON,
                    ResumePolicy::Auto.as_str(),
                    next_eligible_at,
                    i64::from(new_version),
                    now,
                    request.task_id
                ],
            )?;
            tx.execute(
                "DELETE FROM task_leases WHERE task_id = ?1",
                params![request.task_id],
            )?;
            insert_event_tx(
                &tx,
                request.project_id,
                request.task_id,
                EventType::TaskStatusChanged,
                json!({
                    "from": task.status.as_str(),
                    "to": "waiting",
                    "reason": RESOURCE_WAIT_REASON,
                    "resume_policy": ResumePolicy::Auto.as_str(),
                    "resource_kind": request.kind.as_str(),
                    "resource_name": request.name
                }),
                new_version,
                now,
                redactor,
            )?;
            let held = load_task_active_leases_tx(&tx, request.project_id, request.task_id)?;
            for lease in held {
                let next_state = if lease.expires_at <= now {
                    ResourceLeaseState::Expired
                } else {
                    ResourceLeaseState::Released
                };
                tx.execute(
                    "UPDATE resource_leases
                     SET state = ?1, ended_at = ?2
                     WHERE project_id = ?3 AND resource_kind = ?4
                       AND resource_name = ?5 AND lease_epoch = ?6",
                    params![
                        next_state.as_str(),
                        now,
                        lease.project_id,
                        lease.resource_kind.as_str(),
                        lease.resource_name,
                        i64::from(lease.lease_epoch)
                    ],
                )?;
                append_resource_event(
                    &tx,
                    request.project_id,
                    request.task_id,
                    new_version,
                    json!({
                        "action": next_state.as_str(),
                        "resource_kind": lease.resource_kind.as_str(),
                        "resource_name": lease.resource_name,
                        "mode": lease.mode.as_str(),
                        "lease_epoch": lease.lease_epoch,
                        "task_lease_epoch": lease.task_lease_epoch,
                        "expires_at": lease.expires_at
                    }),
                    now,
                    redactor,
                )?;
            }
            crate::eta::recompute_eta_tx(&tx, request.project_id, request.task_id, redactor, now)?;
            tx.commit()?;
            let holder_count = u32::try_from(active.len()).unwrap_or(u32::MAX);
            return Ok(ResourceAcquireOutcome::Waiting {
                task: Task {
                    status: TaskStatus::Waiting,
                    wait_reason: Some(RESOURCE_WAIT_REASON.to_string()),
                    resume_policy: ResumePolicy::Auto,
                    next_eligible_at: Some(next_eligible_at),
                    version: new_version,
                    updated_at: now,
                    ..task
                },
                next_eligible_at,
                holder_count,
            });
        }

        let max_epoch: i64 = tx.query_row(
            "SELECT COALESCE(MAX(lease_epoch), 0) FROM resource_leases
             WHERE project_id = ?1 AND resource_kind = ?2 AND resource_name = ?3",
            params![request.project_id, request.kind.as_str(), request.name],
            |row| row.get(0),
        )?;
        let next_epoch = max_epoch
            .checked_add(1)
            .and_then(|value| u32::try_from(value).ok())
            .filter(|value| *value >= 1)
            .ok_or(StorageError::Resource("resource_lease_epoch"))?;
        let expires_at = now
            .checked_add(i64::from(request.lease_seconds))
            .ok_or(StorageError::Resource("resource_lease_seconds"))?;
        tx.execute(
            "INSERT INTO resource_leases
                (project_id, resource_kind, resource_name, lease_epoch, task_id,
                 task_lease_epoch, mode, state, acquired_at, heartbeat_at, expires_at, ended_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'active', ?8, ?8, ?9, NULL)",
            params![
                request.project_id,
                request.kind.as_str(),
                request.name,
                i64::from(next_epoch),
                request.task_id,
                i64::from(proof.lease_epoch),
                request.mode.as_str(),
                now,
                expires_at
            ],
        )?;
        append_resource_event(
            &tx,
            request.project_id,
            request.task_id,
            task.version,
            json!({
                "action": "acquired",
                "resource_kind": request.kind.as_str(),
                "resource_name": request.name,
                "mode": request.mode.as_str(),
                "lease_epoch": next_epoch,
                "task_lease_epoch": proof.lease_epoch,
                "expires_at": expires_at
            }),
            now,
            redactor,
        )?;
        tx.commit()?;
        Ok(ResourceAcquireOutcome::Acquired {
            lease: ResourceLease {
                project_id: request.project_id.to_string(),
                resource_kind: request.kind,
                resource_name: request.name.to_string(),
                lease_epoch: next_epoch,
                task_id: request.task_id.to_string(),
                task_lease_epoch: proof.lease_epoch,
                mode: request.mode,
                state: ResourceLeaseState::Active,
                acquired_at: now,
                heartbeat_at: now,
                expires_at,
                ended_at: None,
            },
            task,
        })
    }

    /// Renews a current named-resource lease for the owning task. The task
    /// lease proof, stored acquisition task lease epoch and resource lease
    /// epoch must all match; stale, released or expired leases are refused
    /// without mutation.
    pub fn renew_resource_lease(
        &mut self,
        request: &ResourceRenewRequest<'_>,
        proof: LeaseProof<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ResourceLease, StorageError> {
        require_resource_schema(&self.conn)?;
        validate_token("project_id", request.project_id)?;
        validate_token("task_id", request.task_id)?;
        validate_owner(proof.owner)?;
        validate_identity(request.name)?;
        validate_lease_seconds(request.lease_seconds)?;
        ensure_identity_unredacted(redactor, request.kind, request.name)?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = clock.now_unix_seconds();
        let task = load_task(&tx, request.project_id, request.task_id)?;
        if !task.status.requires_lease() {
            return Err(invalid_transition(&task, "resource_lease"));
        }
        require_task_lease_proof(&tx, request.task_id, proof, now)?;
        let lease = load_lease_by_epoch_tx(
            &tx,
            request.project_id,
            request.kind,
            request.name,
            request.lease_epoch,
        )?
        .ok_or(StorageError::Resource("resource_lease_not_found"))?;
        if lease.task_id != request.task_id || lease.task_lease_epoch != proof.lease_epoch {
            return Err(StorageError::Resource("resource_lease_stale"));
        }
        match lease.state {
            ResourceLeaseState::Released => {
                return Err(StorageError::Resource("resource_lease_stale"));
            }
            ResourceLeaseState::Expired => {
                return Err(StorageError::Resource("resource_lease_expired"));
            }
            ResourceLeaseState::Active => {}
        }
        if now >= lease.expires_at {
            return Err(StorageError::Resource("resource_lease_expired"));
        }
        let expires_at = now
            .checked_add(i64::from(request.lease_seconds))
            .ok_or(StorageError::Resource("resource_lease_seconds"))?;
        tx.execute(
            "UPDATE resource_leases
             SET heartbeat_at = ?1, expires_at = ?2
             WHERE project_id = ?3 AND resource_kind = ?4
               AND resource_name = ?5 AND lease_epoch = ?6",
            params![
                now,
                expires_at,
                lease.project_id,
                lease.resource_kind.as_str(),
                lease.resource_name,
                i64::from(lease.lease_epoch)
            ],
        )?;
        append_resource_event(
            &tx,
            &lease.project_id,
            &lease.task_id,
            task.version,
            json!({
                "action": "renewed",
                "resource_kind": lease.resource_kind.as_str(),
                "resource_name": lease.resource_name,
                "mode": lease.mode.as_str(),
                "lease_epoch": lease.lease_epoch,
                "task_lease_epoch": lease.task_lease_epoch,
                "expires_at": expires_at
            }),
            now,
            redactor,
        )?;
        tx.commit()?;
        Ok(ResourceLease {
            heartbeat_at: now,
            expires_at,
            ..lease
        })
    }

    /// Releases a current named-resource lease for the owning task. The same
    /// fence order as renewal applies; an expired or released lease is refused
    /// without mutation.
    pub fn release_resource_lease(
        &mut self,
        request: &ResourceReleaseRequest<'_>,
        proof: LeaseProof<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ResourceLease, StorageError> {
        require_resource_schema(&self.conn)?;
        validate_token("project_id", request.project_id)?;
        validate_token("task_id", request.task_id)?;
        validate_owner(proof.owner)?;
        validate_identity(request.name)?;
        ensure_identity_unredacted(redactor, request.kind, request.name)?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = clock.now_unix_seconds();
        let task = load_task(&tx, request.project_id, request.task_id)?;
        if !task.status.requires_lease() {
            return Err(invalid_transition(&task, "resource_lease"));
        }
        require_task_lease_proof(&tx, request.task_id, proof, now)?;
        let lease = load_lease_by_epoch_tx(
            &tx,
            request.project_id,
            request.kind,
            request.name,
            request.lease_epoch,
        )?
        .ok_or(StorageError::Resource("resource_lease_not_found"))?;
        if lease.task_id != request.task_id || lease.task_lease_epoch != proof.lease_epoch {
            return Err(StorageError::Resource("resource_lease_stale"));
        }
        match lease.state {
            ResourceLeaseState::Released => {
                return Err(StorageError::Resource("resource_lease_stale"));
            }
            ResourceLeaseState::Expired => {
                return Err(StorageError::Resource("resource_lease_expired"));
            }
            ResourceLeaseState::Active => {}
        }
        if now >= lease.expires_at {
            return Err(StorageError::Resource("resource_lease_expired"));
        }
        tx.execute(
            "UPDATE resource_leases
             SET state = 'released', ended_at = ?1
             WHERE project_id = ?2 AND resource_kind = ?3
               AND resource_name = ?4 AND lease_epoch = ?5",
            params![
                now,
                lease.project_id,
                lease.resource_kind.as_str(),
                lease.resource_name,
                i64::from(lease.lease_epoch)
            ],
        )?;
        append_resource_event(
            &tx,
            &lease.project_id,
            &lease.task_id,
            task.version,
            json!({
                "action": "released",
                "resource_kind": lease.resource_kind.as_str(),
                "resource_name": lease.resource_name,
                "mode": lease.mode.as_str(),
                "lease_epoch": lease.lease_epoch,
                "task_lease_epoch": lease.task_lease_epoch,
                "expires_at": lease.expires_at
            }),
            now,
            redactor,
        )?;
        tx.commit()?;
        Ok(ResourceLease {
            state: ResourceLeaseState::Released,
            ended_at: Some(now),
            ..lease
        })
    }

    /// Lists retained lease epochs of one project resource in ascending order,
    /// bounded to the most recent `MAX_RESOURCE_LEASE_LIST` rows.
    pub fn list_resource_leases(
        &self,
        project_id: &str,
        kind: ResourceKind,
        name: &str,
    ) -> Result<Vec<ResourceLease>, StorageError> {
        require_resource_schema(&self.conn)?;
        validate_token("project_id", project_id)?;
        validate_identity(name)?;
        let limit = i64::try_from(MAX_RESOURCE_LEASE_LIST).unwrap_or(i64::MAX);
        let query = "SELECT project_id, resource_kind, resource_name, lease_epoch, task_id, \
                    task_lease_epoch, mode, state, acquired_at, heartbeat_at, expires_at, ended_at
             FROM (
                 SELECT project_id, resource_kind, resource_name, lease_epoch, task_id,
                        task_lease_epoch, mode, state, acquired_at, heartbeat_at, expires_at, ended_at
                 FROM resource_leases
                 WHERE project_id = ?1 AND resource_kind = ?2 AND resource_name = ?3
                 ORDER BY lease_epoch DESC LIMIT ?4
             )
             ORDER BY lease_epoch ASC";
        let mut stmt = self.conn.prepare(query)?;
        let rows = stmt.query_map(
            params![project_id, kind.as_str(), name, limit],
            map_lease_row,
        )?;
        let mut leases = Vec::new();
        for row in rows {
            leases.push(parse_lease_row(row?)?);
        }
        Ok(leases)
    }
}
