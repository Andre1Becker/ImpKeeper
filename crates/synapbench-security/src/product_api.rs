//! WP13 product API read model, contract version 1.
//!
//! Durable task listing/detail and stored-event replay behind the WP02 remote
//! boundary. The trait keeps the HTTP/auth boundary independent from storage;
//! `StorageProductData` maps the existing `Database::list_tasks`,
//! `Database::get_task` and `Database::replay` read paths into fixed product
//! DTOs and fixed error labels without schema changes.

use std::sync::Mutex;

use serde_json::{Value, json};
use synapbench_core::cursor::{CursorError, encode_cursor};
use synapbench_storage::Database;
use synapbench_storage::db::{ReplayOutcome, Task};
use synapbench_storage::error::StorageError;

pub const PRODUCT_API_CONTRACT_VERSION: u32 = 1;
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

/// Exact top-level key set check used by the route layer after redaction.
pub fn has_exact_keys(value: &Value, expected: &[&str]) -> bool {
    value.as_object().is_some_and(|object| {
        object.len() == expected.len() && expected.iter().all(|k| object.contains_key(*k))
    })
}
