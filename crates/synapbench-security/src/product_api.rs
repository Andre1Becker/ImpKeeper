//! WP13 product API read model and write/control boundary, contract versions
//! 1, 2, 3, 4 and 5.
//!
//! Durable task listing/detail and stored-event replay behind the WP02 remote
//! boundary, plus the contract-version-2 task submission and stop/cancel/resume
//! control source, the contract-version-3 steering and global emergency-stop
//! source, the contract-version-4 approval inbox and decision source and the
//! contract-version-5 optional goal binding on task submission. The
//! traits keep the HTTP/auth boundary independent from storage; `StorageProductData`
//! maps the existing `Database::list_tasks`, `Database::get_task` and
//! `Database::replay` read paths, `StorageProductControl` maps the existing
//! storage task-control APIs into fixed product DTOs and fixed error labels,
//! `steer_task` maps `Database::steer_task`,
//! `activate_emergency_stop`/`release_emergency_stop` map the existing storage
//! emergency-stop APIs without schema changes, and `ApprovalStoreSource` maps
//! the accepted in-memory WP02 `ApprovalStore` into the fixed approval summary
//! and decision boundary.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use synapbench_core::clock::Clock;
use synapbench_core::cursor::{CursorError, encode_cursor};
use synapbench_core::redaction::Redactor;
use synapbench_storage::Database;
use synapbench_storage::db::{ReplayOutcome, Task};
use synapbench_storage::emergency_stop::{EmergencyStopState, EmergencyTaskRef};
use synapbench_storage::error::StorageError;
use synapbench_storage::orchestrator::SteerUpdate;

use crate::approvals::{
    Approval, ApprovalError, ApprovalStatus, ApprovalStore, OwnerPrincipal, ReauthProof,
};

pub const PRODUCT_API_CONTRACT_VERSION: u32 = 5;
/// Bounded task listing cap; a larger project returns the first
/// `PRODUCT_TASK_LIST_LIMIT` tasks in ascending `task_id` order with
/// `truncated: true`.
pub const PRODUCT_TASK_LIST_LIMIT: usize = 256;

pub const PRODUCT_ERROR_INVALID_CURSOR: &str = "invalid_cursor";
pub const PRODUCT_ERROR_CURSOR_BINDING_MISMATCH: &str = "cursor_binding_mismatch";
pub const PRODUCT_ERROR_RESYNC_REQUIRED: &str = "resync_required";
pub const PRODUCT_ERROR_NOT_FOUND: &str = "not_found";
pub const PRODUCT_ERROR_INVALID_QUERY: &str = "invalid_query";
pub const PRODUCT_ERROR_SOURCE_UNAVAILABLE: &str = "source_unavailable";
pub const PRODUCT_ERROR_INVALID_BODY: &str = "invalid_body";
pub const PRODUCT_ERROR_TASK_ALREADY_EXISTS: &str = "task_already_exists";
pub const PRODUCT_ERROR_VERSION_CONFLICT: &str = "version_conflict";
pub const PRODUCT_ERROR_INVALID_TRANSITION: &str = "invalid_transition";
pub const PRODUCT_ERROR_MISSING_CHECKPOINT: &str = "missing_checkpoint";
pub const PRODUCT_ERROR_CONTROL_BLOCKED: &str = "control_blocked";
pub const PRODUCT_ERROR_FRESH_REAUTH_REQUIRED: &str = "fresh_reauth_required";
pub const PRODUCT_ERROR_OWNER_REQUIRED: &str = "owner_required";
pub const PRODUCT_ERROR_SCOPE_MISMATCH: &str = "scope_mismatch";
pub const PRODUCT_ERROR_APPROVAL_EXPIRED: &str = "approval_expired";

/// Exact approval-summary keys shared by the contract-version-4 inbox listing
/// and decision response. `decided_at` and `decided_by` are `null` unless the
/// approval is approved or denied.
pub const PRODUCT_APPROVAL_KEYS: [&str; 16] = [
    "approval_id",
    "project_id",
    "task_id",
    "tool",
    "operation",
    "target",
    "parameters",
    "credential_scope",
    "risk",
    "scope_hash",
    "status",
    "created_at",
    "expires_at",
    "one_time",
    "decided_at",
    "decided_by",
];
/// Exact response body keys for the approval inbox listing route.
pub const PRODUCT_APPROVAL_LIST_KEYS: [&str; 4] =
    ["contract_version", "project_id", "approvals", "truncated"];
/// Exact response body keys for the approval decision route.
pub const PRODUCT_APPROVAL_RESPONSE_KEYS: [&str; 2] = ["contract_version", "approval"];
/// Bounded approval-inbox listing cap; a project with more pending approvals
/// returns the first `PRODUCT_APPROVAL_LIST_LIMIT` entries with `truncated: true`.
pub const PRODUCT_APPROVAL_LIST_LIMIT: usize = 256;
/// Length of the lowercase hexadecimal approval scope hash.
pub const PRODUCT_APPROVAL_HASH_CHARS: usize = 64;

/// Exact response body keys for the task submission and control routes.
pub const PRODUCT_WRITE_RESPONSE_KEYS: [&str; 2] = ["contract_version", "task"];
pub const PRODUCT_TASK_ID_MAX_BYTES: usize = 64;
/// Maximum character length of the optional submission `goal`; mirrors the
/// runner's `MAX_GOAL_CHARS` and the storage goal-binding bound.
pub const PRODUCT_MAX_GOAL_CHARS: usize = 512;
pub const PRODUCT_MAX_EXPECTED_VERSION: u32 = 1_000_000;
/// Contract-version-3 steering limits mirroring the storage steering
/// validation: at most 16 invalidated steps and approvals, an optional note of
/// 1..=256 characters and a non-negative `from_step` up to `PRODUCT_MAX_STEP`.
pub const PRODUCT_MAX_STEER_ITEMS: usize = 16;
pub const PRODUCT_MAX_NOTE_CHARS: usize = 256;
pub const PRODUCT_MAX_STEP: i64 = 1_000_000;
/// Contract-version-3 emergency-stop release selection cap.
pub const PRODUCT_MAX_EMERGENCY_SELECTION: usize = 64;
/// Maximum character length of one release-selection token; mirrors the
/// trusted-host emergency-stop actor/token bound so a halted task or project
/// accepted by storage can always be named in a release selection.
pub const PRODUCT_SELECTION_TOKEN_MAX_CHARS: usize = 128;
/// Exact response body keys for the emergency-stop state object.
pub const PRODUCT_EMERGENCY_STOP_KEYS: [&str; 7] = [
    "active",
    "version",
    "stop_epoch",
    "last_actor",
    "activated_at",
    "released_at",
    "updated_at",
];

/// Task summary keys shared by the list and detail resources. The body
/// wrapper key (`tasks` vs `task`) is added by the route layer.
pub const PRODUCT_TASK_KEYS: [&str; 9] = [
    "task_id",
    "status",
    "step",
    "version",
    "attempt",
    "wait_reason",
    "resume_policy",
    "next_eligible_at",
    "updated_at",
];

/// Event envelope keys emitted on the SSE stream. No reasoning/thinking keys
/// are ever added by the server.
pub const PRODUCT_EVENT_KEYS: [&str; 8] = [
    "seq",
    "project_id",
    "task_id",
    "type",
    "payload",
    "state_version",
    "created_at",
    "schema_version",
];

pub const PRODUCT_FRAME_KEYS: [&str; 3] = ["contract_version", "cursor", "event"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductTask {
    pub task_id: String,
    pub status: String,
    pub step: i64,
    pub version: u32,
    pub attempt: u32,
    pub wait_reason: Option<String>,
    pub resume_policy: String,
    pub next_eligible_at: Option<i64>,
    pub updated_at: i64,
}

impl ProductTask {
    fn from_storage(task: Task) -> Self {
        Self {
            task_id: task.task_id,
            status: task.status.as_str().to_string(),
            step: task.step,
            version: task.version,
            attempt: task.attempt,
            wait_reason: task.wait_reason,
            resume_policy: task.resume_policy.as_str().to_string(),
            next_eligible_at: task.next_eligible_at,
            updated_at: task.updated_at,
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "task_id": self.task_id,
            "status": self.status,
            "step": self.step,
            "version": self.version,
            "attempt": self.attempt,
            "wait_reason": self.wait_reason,
            "resume_policy": self.resume_policy,
            "next_eligible_at": self.next_eligible_at,
            "updated_at": self.updated_at,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProductEvent {
    pub seq: i64,
    pub project_id: String,
    pub task_id: String,
    pub event_type: String,
    pub payload: Value,
    pub state_version: u32,
    pub created_at: i64,
    pub schema_version: u32,
    /// Signed cursor anchored at this event's sequence; carried beside the
    /// envelope in the SSE frame and never inside the event object.
    pub cursor: String,
}

impl ProductEvent {
    pub fn envelope_json(&self) -> Value {
        json!({
            "seq": self.seq,
            "project_id": self.project_id,
            "task_id": self.task_id,
            "type": self.event_type,
            "payload": self.payload,
            "state_version": self.state_version,
            "created_at": self.created_at,
            "schema_version": self.schema_version,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProductReplay {
    Events {
        events: Vec<ProductEvent>,
        next_cursor: Option<String>,
    },
    ResyncRequired {
        min_seq: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProductDataError {
    NotFound,
    InvalidCursor,
    CursorBindingMismatch,
    ResyncRequired { min_seq: i64 },
    Unavailable,
}

impl ProductDataError {
    pub fn label(&self) -> &'static str {
        match self {
            Self::NotFound => PRODUCT_ERROR_NOT_FOUND,
            Self::InvalidCursor => PRODUCT_ERROR_INVALID_CURSOR,
            Self::CursorBindingMismatch => PRODUCT_ERROR_CURSOR_BINDING_MISMATCH,
            Self::ResyncRequired { .. } => PRODUCT_ERROR_RESYNC_REQUIRED,
            Self::Unavailable => PRODUCT_ERROR_SOURCE_UNAVAILABLE,
        }
    }
}

pub trait ProductDataSource: Send + Sync {
    /// Returns at most `PRODUCT_TASK_LIST_LIMIT + 1` tasks in ascending
    /// `task_id` order (the caller derives the truncation flag and the cap).
    fn list_tasks(&self, project_id: &str) -> Result<Vec<ProductTask>, ProductDataError>;
    fn get_task(&self, project_id: &str, task_id: &str) -> Result<ProductTask, ProductDataError>;
    fn replay_events(
        &self,
        project_id: &str,
        task_id: &str,
        cursor: Option<&str>,
    ) -> Result<ProductReplay, ProductDataError>;
}

/// Durable SQLite-backed product data source over the existing storage read
/// APIs. One connection is shared behind a mutex; the trusted host may write
/// through a second connection to the same WAL database.
pub struct StorageProductData {
    db: Mutex<Database>,
}

impl StorageProductData {
    pub fn new(db: Database) -> Self {
        Self { db: Mutex::new(db) }
    }
}

fn map_storage_error(error: StorageError) -> ProductDataError {
    match error {
        StorageError::TaskNotFound { .. } | StorageError::ProjectMismatch { .. } => {
            ProductDataError::NotFound
        }
        StorageError::Cursor(CursorError::CrossProject | CursorError::CrossTask) => {
            ProductDataError::CursorBindingMismatch
        }
        StorageError::Cursor(_) | StorageError::FutureCursor { .. } => {
            ProductDataError::InvalidCursor
        }
        _ => ProductDataError::Unavailable,
    }
}

impl ProductDataSource for StorageProductData {
    fn list_tasks(&self, project_id: &str) -> Result<Vec<ProductTask>, ProductDataError> {
        let db = self.db.lock().map_err(|_| ProductDataError::Unavailable)?;
        let tasks = db
            .list_tasks_bounded(project_id, PRODUCT_TASK_LIST_LIMIT)
            .map_err(map_storage_error)?;
        Ok(tasks.into_iter().map(ProductTask::from_storage).collect())
    }

    fn get_task(&self, project_id: &str, task_id: &str) -> Result<ProductTask, ProductDataError> {
        let db = self.db.lock().map_err(|_| ProductDataError::Unavailable)?;
        db.get_task(project_id, task_id)
            .map(ProductTask::from_storage)
            .map_err(map_storage_error)
    }

    fn replay_events(
        &self,
        project_id: &str,
        task_id: &str,
        cursor: Option<&str>,
    ) -> Result<ProductReplay, ProductDataError> {
        let db = self.db.lock().map_err(|_| ProductDataError::Unavailable)?;
        let secret = db.cursor_secret().map_err(map_storage_error)?;
        if secret.is_empty() {
            return Err(ProductDataError::Unavailable);
        }
        match db.replay(project_id, task_id, cursor) {
            Ok(ReplayOutcome::ResyncRequired { min_seq, .. }) => {
                Ok(ProductReplay::ResyncRequired { min_seq })
            }
            Ok(ReplayOutcome::Events(page)) => {
                let mut events = Vec::with_capacity(page.events.len());
                for envelope in page.events {
                    let cursor = encode_cursor(&secret, project_id, task_id, envelope.seq)
                        .map_err(|_| ProductDataError::Unavailable)?;
                    events.push(ProductEvent {
                        seq: envelope.seq,
                        project_id: envelope.project_id,
                        task_id: envelope.task_id,
                        event_type: envelope.event_type.as_str().to_string(),
                        payload: envelope.payload,
                        state_version: envelope.state_version,
                        created_at: envelope.created_at,
                        schema_version: envelope.schema_version,
                        cursor,
                    });
                }
                Ok(ProductReplay::Events {
                    events,
                    next_cursor: page.next_cursor,
                })
            }
            Err(error) => Err(map_storage_error(error)),
        }
    }
}

/// Fixed task-control actions exposed by the product API write route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProductControlAction {
    Stop,
    Cancel,
    Resume,
}

impl ProductControlAction {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "stop" => Some(Self::Stop),
            "cancel" => Some(Self::Cancel),
            "resume" => Some(Self::Resume),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Cancel => "cancel",
            Self::Resume => "resume",
        }
    }
}

/// Fixed control refusal labels mapped to HTTP statuses by the route layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProductControlError {
    NotFound,
    AlreadyExists,
    VersionConflict,
    InvalidTransition,
    MissingCheckpoint,
    Blocked,
    InvalidBody,
    Unavailable,
}

impl ProductControlError {
    pub fn label(&self) -> &'static str {
        match self {
            Self::NotFound => PRODUCT_ERROR_NOT_FOUND,
            Self::AlreadyExists => PRODUCT_ERROR_TASK_ALREADY_EXISTS,
            Self::VersionConflict => PRODUCT_ERROR_VERSION_CONFLICT,
            Self::InvalidTransition => PRODUCT_ERROR_INVALID_TRANSITION,
            Self::MissingCheckpoint => PRODUCT_ERROR_MISSING_CHECKPOINT,
            Self::Blocked => PRODUCT_ERROR_CONTROL_BLOCKED,
            Self::InvalidBody => PRODUCT_ERROR_INVALID_BODY,
            Self::Unavailable => PRODUCT_ERROR_SOURCE_UNAVAILABLE,
        }
    }

    pub fn status(&self) -> u16 {
        match self {
            Self::NotFound => 404,
            Self::InvalidBody => 400,
            Self::AlreadyExists
            | Self::VersionConflict
            | Self::InvalidTransition
            | Self::MissingCheckpoint
            | Self::Blocked => 409,
            Self::Unavailable => 503,
        }
    }
}

/// Contract-version-3 steering update passed to `Database::steer_task`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductSteerUpdate {
    pub from_step: i64,
    pub invalidated_steps: Vec<i64>,
    pub invalidated_approvals: Vec<String>,
    pub note: Option<String>,
}

/// Contract-version-3 emergency-stop state DTO with the fixed seven-key shape.
/// The per-task halted snapshot, uncertain effects and triggers stay out of
/// the product API so no foreign-project task or journal data leaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductEmergencyStopState {
    pub active: bool,
    pub version: u32,
    pub stop_epoch: u32,
    pub last_actor: String,
    pub activated_at: Option<i64>,
    pub released_at: Option<i64>,
    pub updated_at: i64,
}

impl ProductEmergencyStopState {
    fn from_storage(state: EmergencyStopState) -> Self {
        Self {
            active: state.active,
            version: state.version,
            stop_epoch: state.stop_epoch,
            last_actor: state.last_actor,
            activated_at: state.activated_at,
            released_at: state.released_at,
            updated_at: state.updated_at,
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "active": self.active,
            "version": self.version,
            "stop_epoch": self.stop_epoch,
            "last_actor": self.last_actor,
            "activated_at": self.activated_at,
            "released_at": self.released_at,
            "updated_at": self.updated_at,
        })
    }
}

/// Trusted-host task submission and control boundary. The HTTP layer never
/// infers the expected task version and never fabricates a mid-run checkpoint;
/// the only checkpoint it can create is the documented initial step-0 goal
/// binding of a goal-bearing task submission.
pub trait ProductControlSource: Send + Sync {
    fn submit_task(
        &self,
        project_id: &str,
        task_id: &str,
        goal: Option<&str>,
    ) -> Result<ProductTask, ProductControlError>;
    fn control_task(
        &self,
        project_id: &str,
        task_id: &str,
        action: ProductControlAction,
        expected_version: u32,
    ) -> Result<ProductTask, ProductControlError>;
    fn steer_task(
        &self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        update: &ProductSteerUpdate,
    ) -> Result<ProductTask, ProductControlError>;
    fn activate_emergency_stop(
        &self,
        actor: &str,
    ) -> Result<ProductEmergencyStopState, ProductControlError>;
    fn release_emergency_stop(
        &self,
        actor: &str,
        expected_version: u32,
        selected: &[(String, String)],
    ) -> Result<ProductEmergencyStopState, ProductControlError>;
}

/// Durable SQLite-backed control source over the existing storage task-control
/// APIs. It uses a second connection to the same WAL database with the injected
/// clock and redactor; expected-version checks, guard ordering and atomicity
/// stay with the storage control methods.
pub struct StorageProductControl {
    db: Mutex<Database>,
    clock: Arc<dyn Clock>,
    redactor: Redactor,
}

impl StorageProductControl {
    pub fn new(db: Database, clock: Arc<dyn Clock>, redactor: Redactor) -> Self {
        Self {
            db: Mutex::new(db),
            clock,
            redactor,
        }
    }
}

fn map_control_error(error: StorageError) -> ProductControlError {
    match error {
        StorageError::TaskNotFound { .. } | StorageError::ProjectMismatch { .. } => {
            ProductControlError::NotFound
        }
        StorageError::TaskAlreadyExists { .. } => ProductControlError::AlreadyExists,
        StorageError::VersionConflict { .. } => ProductControlError::VersionConflict,
        StorageError::InvalidTaskTransition { .. } => ProductControlError::InvalidTransition,
        StorageError::MissingCheckpoint { .. } => ProductControlError::MissingCheckpoint,
        StorageError::InvalidSteer(_) => ProductControlError::InvalidBody,
        // Goal-binding validation refusals (`goal` bounds, `goal_redaction`
        // fail-closed redactor change) are input refusals of the submission
        // route, like the steering body rules; every other `InvalidInput`
        // failure keeps the generic `source_unavailable` answer.
        StorageError::InvalidInput(label) if label == "goal" || label == "goal_redaction" => {
            ProductControlError::InvalidBody
        }
        StorageError::Emergency(label) => match label {
            "emergency_stop_version_conflict" => ProductControlError::VersionConflict,
            "emergency_stop_selection"
            | "emergency_stop_selection_duplicate"
            | "emergency_stop_actor" => ProductControlError::InvalidBody,
            // `emergency_stop_active`, `emergency_stop_not_released`,
            // `emergency_stop_already_active`, `emergency_stop_not_active`,
            // `emergency_stop_task_ineligible` and every other stop guard are
            // trusted-host refusals answered as `control_blocked`.
            _ => ProductControlError::Blocked,
        },
        StorageError::Loop(_) | StorageError::Drift(_) | StorageError::Quota(_) => {
            ProductControlError::Blocked
        }
        _ => ProductControlError::Unavailable,
    }
}

impl ProductControlSource for StorageProductControl {
    fn submit_task(
        &self,
        project_id: &str,
        task_id: &str,
        goal: Option<&str>,
    ) -> Result<ProductTask, ProductControlError> {
        let mut db = self
            .db
            .lock()
            .map_err(|_| ProductControlError::Unavailable)?;
        match goal {
            Some(goal) => db
                .create_task_with_goal(
                    project_id,
                    task_id,
                    goal,
                    self.clock.as_ref(),
                    &self.redactor,
                )
                .map(|_| ()),
            None => db
                .create_task(project_id, task_id, self.clock.as_ref(), &self.redactor)
                .map(|_| ()),
        }
        .map_err(map_control_error)?;
        db.get_task(project_id, task_id)
            .map(ProductTask::from_storage)
            .map_err(map_control_error)
    }

    fn control_task(
        &self,
        project_id: &str,
        task_id: &str,
        action: ProductControlAction,
        expected_version: u32,
    ) -> Result<ProductTask, ProductControlError> {
        let mut db = self
            .db
            .lock()
            .map_err(|_| ProductControlError::Unavailable)?;
        // Resolve the task before any control guard so unknown and
        // foreign-project tasks always answer `not_found` (no existence
        // oracle from a different guard precedence).
        db.get_task(project_id, task_id)
            .map_err(map_control_error)?;
        let task = match action {
            ProductControlAction::Stop => db.stop_task(
                project_id,
                task_id,
                expected_version,
                self.clock.as_ref(),
                &self.redactor,
            ),
            ProductControlAction::Cancel => db.cancel_task(
                project_id,
                task_id,
                expected_version,
                self.clock.as_ref(),
                &self.redactor,
            ),
            ProductControlAction::Resume => db.resume_task(
                project_id,
                task_id,
                expected_version,
                self.clock.as_ref(),
                &self.redactor,
            ),
        }
        .map_err(map_control_error)?;
        Ok(ProductTask::from_storage(task))
    }

    fn steer_task(
        &self,
        project_id: &str,
        task_id: &str,
        expected_version: u32,
        update: &ProductSteerUpdate,
    ) -> Result<ProductTask, ProductControlError> {
        let mut db = self
            .db
            .lock()
            .map_err(|_| ProductControlError::Unavailable)?;
        // Resolve the task before the steering validation so unknown and
        // foreign-project tasks always answer `not_found` (no existence oracle
        // from a different guard precedence).
        db.get_task(project_id, task_id)
            .map_err(map_control_error)?;
        let steer = SteerUpdate {
            from_step: update.from_step,
            invalidated_steps: update.invalidated_steps.clone(),
            invalidated_approvals: update.invalidated_approvals.clone(),
            note: update.note.clone(),
        };
        let (_record, task) = db
            .steer_task(
                project_id,
                task_id,
                expected_version,
                &steer,
                self.clock.as_ref(),
                &self.redactor,
            )
            .map_err(map_control_error)?;
        Ok(ProductTask::from_storage(task))
    }

    fn activate_emergency_stop(
        &self,
        actor: &str,
    ) -> Result<ProductEmergencyStopState, ProductControlError> {
        let mut db = self
            .db
            .lock()
            .map_err(|_| ProductControlError::Unavailable)?;
        let report = db
            .activate_emergency_stop(actor, self.clock.as_ref())
            .map_err(map_control_error)?;
        Ok(ProductEmergencyStopState::from_storage(report.state))
    }

    fn release_emergency_stop(
        &self,
        actor: &str,
        expected_version: u32,
        selected: &[(String, String)],
    ) -> Result<ProductEmergencyStopState, ProductControlError> {
        let mut db = self
            .db
            .lock()
            .map_err(|_| ProductControlError::Unavailable)?;
        let refs: Vec<EmergencyTaskRef> = selected
            .iter()
            .map(|(project_id, task_id)| EmergencyTaskRef {
                project_id: project_id.clone(),
                task_id: task_id.clone(),
            })
            .collect();
        let report = db
            .release_emergency_stop(actor, expected_version, &refs, self.clock.as_ref())
            .map_err(map_control_error)?;
        Ok(ProductEmergencyStopState::from_storage(report.state))
    }
}

/// Fixed approval decision values accepted by the contract-version-4 decision
/// route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProductApprovalDecision {
    Approve,
    Deny,
}

impl ProductApprovalDecision {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "approve" => Some(Self::Approve),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Deny => "deny",
        }
    }

    /// Fixed audit action label for an allowed decision.
    pub fn audit_action(self) -> &'static str {
        match self {
            Self::Approve => "approval_approve",
            Self::Deny => "approval_deny",
        }
    }
}

/// Fixed approval refusal labels mapped to HTTP statuses by the route layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProductApprovalError {
    NotFound,
    ScopeMismatch,
    InvalidTransition,
    Expired,
    FreshReauthRequired,
    Unavailable,
}

impl ProductApprovalError {
    pub fn label(&self) -> &'static str {
        match self {
            Self::NotFound => PRODUCT_ERROR_NOT_FOUND,
            Self::ScopeMismatch => PRODUCT_ERROR_SCOPE_MISMATCH,
            Self::InvalidTransition => PRODUCT_ERROR_INVALID_TRANSITION,
            Self::Expired => PRODUCT_ERROR_APPROVAL_EXPIRED,
            Self::FreshReauthRequired => PRODUCT_ERROR_FRESH_REAUTH_REQUIRED,
            Self::Unavailable => PRODUCT_ERROR_SOURCE_UNAVAILABLE,
        }
    }

    pub fn status(&self) -> u16 {
        match self {
            Self::NotFound => 404,
            Self::FreshReauthRequired => 403,
            Self::ScopeMismatch | Self::InvalidTransition | Self::Expired => 409,
            Self::Unavailable => 503,
        }
    }
}

/// Contract-version-4 approval summary DTO with the fixed sixteen-key shape.
/// `decided_at` and `decided_by` stay `null` unless the approval is approved
/// or denied.
#[derive(Debug, Clone, PartialEq)]
pub struct ProductApproval {
    pub approval_id: String,
    pub project_id: String,
    pub task_id: String,
    pub tool: String,
    pub operation: String,
    pub target: String,
    pub parameters: Value,
    pub credential_scope: Vec<String>,
    pub risk: String,
    pub scope_hash: String,
    pub status: String,
    pub created_at: i64,
    pub expires_at: Option<i64>,
    pub one_time: bool,
    pub decided_at: Option<i64>,
    pub decided_by: Option<String>,
}

impl ProductApproval {
    fn from_store(approval: Approval) -> Self {
        let (status, decided_at, decided_by) = match &approval.status {
            ApprovalStatus::Pending => ("pending", None, None),
            ApprovalStatus::Approved {
                decided_by,
                decided_at,
                ..
            } => ("approved", Some(*decided_at), Some(decided_by.clone())),
            ApprovalStatus::Denied { decided_at } => ("denied", Some(*decided_at), None),
            ApprovalStatus::Invalidated { .. } => ("invalidated", None, None),
            ApprovalStatus::Consumed { .. } => ("consumed", None, None),
            ApprovalStatus::Expired { .. } => ("expired", None, None),
        };
        Self {
            approval_id: approval.id,
            project_id: approval.scope.project_id,
            task_id: approval.scope.task_id,
            tool: approval.scope.tool,
            operation: approval.scope.operation,
            target: approval.scope.target,
            parameters: approval.scope.parameters,
            credential_scope: approval.scope.credential_scope,
            risk: approval.scope.risk.as_str().to_string(),
            scope_hash: approval.scope_hash,
            status: status.to_string(),
            created_at: approval.created_at,
            expires_at: approval.expires_at,
            one_time: approval.one_time,
            decided_at,
            decided_by,
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "approval_id": self.approval_id,
            "project_id": self.project_id,
            "task_id": self.task_id,
            "tool": self.tool,
            "operation": self.operation,
            "target": self.target,
            "parameters": self.parameters,
            "credential_scope": self.credential_scope,
            "risk": self.risk,
            "scope_hash": self.scope_hash,
            "status": self.status,
            "created_at": self.created_at,
            "expires_at": self.expires_at,
            "one_time": self.one_time,
            "decided_at": self.decided_at,
            "decided_by": self.decided_by,
        })
    }
}

/// Typed trusted-host input of one approval decision. The HTTP layer supplies
/// the authenticated session's id and fresh reauthentication timestamp; the
/// adapter derives the `ReauthProof` inside the security crate so model or
/// tool input cannot fabricate authority.
pub struct ProductApprovalDecisionRequest<'a> {
    pub project_id: &'a str,
    pub approval_id: &'a str,
    pub decision: ProductApprovalDecision,
    pub expected_scope_hash: &'a str,
    pub actor: &'a str,
    pub session_id: &'a str,
    pub reauthenticated_at: i64,
}

/// Trusted-host approval inbox and decision boundary. Reading never
/// authorizes; only `decide` can change an approval in the WP02 store.
pub trait ProductApprovalSource: Send + Sync {
    /// Pending approvals whose scope project is `project_id`, sorted ascending
    /// by `approval_id`.
    fn list_pending(&self, project_id: &str) -> Result<Vec<ProductApproval>, ProductApprovalError>;
    fn decide(
        &self,
        request: &ProductApprovalDecisionRequest<'_>,
    ) -> Result<ProductApproval, ProductApprovalError>;
}

/// Approval source over the accepted in-memory WP02 `ApprovalStore`.
pub struct ApprovalStoreSource {
    store: Arc<ApprovalStore>,
}

impl ApprovalStoreSource {
    pub fn new(store: Arc<ApprovalStore>) -> Self {
        Self { store }
    }
}

fn map_approval_error(error: ApprovalError) -> ProductApprovalError {
    match error {
        ApprovalError::NotFound => ProductApprovalError::NotFound,
        ApprovalError::NotPending | ApprovalError::NotApproved | ApprovalError::AlreadyConsumed => {
            ProductApprovalError::InvalidTransition
        }
        ApprovalError::Expired => ProductApprovalError::Expired,
        ApprovalError::MaterialChange => ProductApprovalError::ScopeMismatch,
        ApprovalError::ReauthRequired => ProductApprovalError::FreshReauthRequired,
        ApprovalError::ModelAuthorityDenied => ProductApprovalError::Unavailable,
    }
}

impl ProductApprovalSource for ApprovalStoreSource {
    fn list_pending(&self, project_id: &str) -> Result<Vec<ProductApproval>, ProductApprovalError> {
        let mut pending: Vec<Approval> = self
            .store
            .list_pending()
            .into_iter()
            .filter(|approval| approval.scope.project_id == project_id)
            .collect();
        pending.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(pending
            .into_iter()
            .map(ProductApproval::from_store)
            .collect())
    }

    fn decide(
        &self,
        request: &ProductApprovalDecisionRequest<'_>,
    ) -> Result<ProductApproval, ProductApprovalError> {
        let approval = self
            .store
            .get(request.approval_id)
            .ok_or(ProductApprovalError::NotFound)?;
        // An approval of another project is indistinguishable from a missing
        // one (no cross-project existence oracle).
        if approval.scope.project_id != request.project_id {
            return Err(ProductApprovalError::NotFound);
        }
        // The decision is bound to the exact scope hash the owner saw; a
        // mismatch leaves the stored approval untouched.
        if approval.scope_hash != request.expected_scope_hash {
            return Err(ProductApprovalError::ScopeMismatch);
        }
        if !matches!(approval.status, ApprovalStatus::Pending) {
            return Err(ProductApprovalError::InvalidTransition);
        }
        let now = self.store.now_unix_seconds();
        if approval
            .expires_at
            .is_some_and(|expires_at| now >= expires_at)
        {
            return Err(ProductApprovalError::Expired);
        }
        match request.decision {
            ProductApprovalDecision::Approve => {
                let principal = OwnerPrincipal::owner();
                let proof = ReauthProof::from_authenticated_session(
                    &principal,
                    request.session_id,
                    request.reauthenticated_at,
                );
                self.store
                    .approve(&approval.id, &approval.scope, request.actor, Some(&proof))
                    .map_err(map_approval_error)?;
            }
            ProductApprovalDecision::Deny => {
                self.store.deny(&approval.id).map_err(map_approval_error)?;
            }
        }
        let decided = self
            .store
            .get(&approval.id)
            .ok_or(ProductApprovalError::Unavailable)?;
        Ok(ProductApproval::from_store(decided))
    }
}

/// Exact top-level key set check used by the route layer after redaction.
pub fn has_exact_keys(value: &Value, expected: &[&str]) -> bool {
    value.as_object().is_some_and(|object| {
        object.len() == expected.len() && expected.iter().all(|k| object.contains_key(*k))
    })
}
