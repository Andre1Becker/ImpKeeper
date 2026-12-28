use impkeeper_core::cursor::CursorError;
use impkeeper_core::ids::RandomError;
use impkeeper_core::redaction::RedactionError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("cursor error: {0}")]
    Cursor(#[from] CursorError),
    #[error("redaction error: {0}")]
    Redaction(#[from] RedactionError),
    #[error("randomness error: {0}")]
    Random(#[from] RandomError),
    #[error("unknown event type: {0}")]
    UnknownEventType(String),
    #[error("unknown task status: {0}")]
    UnknownTaskStatus(String),
    #[error("unknown journal state: {0}")]
    UnknownJournalState(String),
    #[error("task {task_id} not found")]
    TaskNotFound { task_id: String },
    #[error("task {task_id} belongs to project {expected}, not {actual}")]
    ProjectMismatch {
        task_id: String,
        expected: String,
        actual: String,
    },
    #[error("task {task_id} already exists")]
    TaskAlreadyExists { task_id: String },
    #[error("version conflict for task {task_id}: expected {expected}, found {found}")]
    VersionConflict {
        task_id: String,
        expected: u32,
        found: u32,
    },
    #[error("journal entry {idem_key} not found")]
    JournalNotFound { idem_key: String },
    #[error("invalid journal transition for {idem_key}: {from} -> {to}")]
    InvalidJournalTransition {
        idem_key: String,
        from: String,
        to: String,
    },
    #[error("conflicting journal entry for idempotency key {idem_key}")]
    JournalConflict { idem_key: String },
    #[error("cursor secret is missing; open the database with open_migrated")]
    MissingCursorSecret,
    #[error("cursor sequence {cursor_seq} is ahead of the latest sequence {max_seq}")]
    FutureCursor { cursor_seq: i64, max_seq: i64 },
    #[error("fixture receiver error: {0}")]
    Receiver(String),
    #[error("invalid task transition for {task_id}: {from} -> {to}")]
    InvalidTaskTransition {
        task_id: String,
        from: String,
        to: String,
    },
    #[error("task {task_id} has no active lease")]
    LeaseNotFound { task_id: String },
    #[error("lease for task {task_id} is held by another owner or epoch")]
    StaleLease { task_id: String },
    #[error("lease for task {task_id} expired")]
    LeaseExpired { task_id: String },
    #[error("task {task_id} has no checkpoint")]
    MissingCheckpoint { task_id: String },
    #[error("restart settings are unchanged for task {task_id}")]
    SettingsUnchanged { task_id: String },
    #[error("task {task_id} has a dispatched effect")]
    EffectInFlight { task_id: String },
    #[error("task {task_id} still has an active lease")]
    LeaseActive { task_id: String },
    #[error("invalid stored value: {0}")]
    InvalidStoredValue(String),
    #[error("eta error: {0}")]
    Eta(&'static str),
    #[error("delegation slot is already reserved or cannot be settled")]
    DelegationConflict,
    #[error("delegation slot was not found")]
    DelegationNotFound,
    #[error("delegation slot depth limit exceeded")]
    DelegationDepth,
    #[error("delegation attempt fence is not current and open")]
    DelegationFence,
    #[error("task {task_id} cannot complete while required delegation slots are not verified")]
    DelegationJoinBlocked { task_id: String },
    #[error("invalid steering update: {0}")]
    InvalidSteer(&'static str),
    #[error("invalid orchestrator input: {0}")]
    InvalidInput(String),
    #[error("competing-write conflict rule violation: {0}")]
    Conflict(&'static str),
    #[error("task {task_id} cannot complete while a competing-write conflict is open")]
    ConflictReviewBlocked { task_id: String },
    #[error("loop detection rule violation: {0}")]
    Loop(&'static str),
    #[error("drift or stagnation rule violation: {0}")]
    Drift(&'static str),
    #[error("trigger scheduling rule violation: {0}")]
    Trigger(&'static str),
    #[error("task fork rule violation: {0}")]
    Fork(&'static str),
    #[error("file change rule violation: {0}")]
    FileChange(&'static str),
    #[error("conversation rule violation: {0}")]
    Conversation(&'static str),
    /// A started first-run setup is not activated yet (Q300, Q303).
    #[error("setup.incomplete")]
    SetupIncomplete,
    #[error("emergency stop rule violation: {0}")]
    Emergency(&'static str),
    #[error("resource arbitration rule violation: {0}")]
    Resource(&'static str),
    #[error("impact budget rule violation: {0}")]
    Impact(&'static str),
    #[error("session handover rule violation: {0}")]
    Handover(&'static str),
    #[error("quota or failover rule violation: {0}")]
    Quota(&'static str),
    #[error("route policy rule violation: {0}")]
    RoutePolicy(&'static str),
    #[error("approval store rule violation: {0}")]
    Approval(&'static str),
    #[error("context engine rule violation: {0}")]
    Context(&'static str),
    #[error("knowledge rule violation: {0}")]
    Knowledge(&'static str),
    #[error("extension rule violation: {0}")]
    Extension(&'static str),
    #[error("activity or achievement rule violation: {0}")]
    Activity(&'static str),
    #[error("version conflict for trigger {trigger_id}: expected {expected}, found {found}")]
    TriggerVersionConflict {
        trigger_id: String,
        expected: u32,
        found: u32,
    },
}
