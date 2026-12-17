//! SQLite storage, migrations, atomic state/event persistence, replay cursors,
//! journal-based recovery and the WP05 orchestrator persistence boundary.

pub mod db;
pub mod delegation;
pub mod error;
mod evidence;
pub mod migrations;
pub mod orchestrator;
pub mod receiver;

pub use db::{
    Checkpoint, Database, JournalEntry, JournalState, NewEffect, RecoveryOutcome, ReplayOutcome,
    Task, Transition,
};
pub use delegation::{
    DelegationFence, DelegationJoin, DelegationRecord, DelegationSlot, DelegationState,
};
pub use error::StorageError;
pub use evidence::{
    CheckpointDelegationLink, CheckpointEvidenceRequest, DelegationReceipt, LinkedCheckpoint,
    MAX_CHECKPOINT_DELEGATION_LINKS,
};
pub use migrations::{AppliedMigration, MIGRATIONS};
pub use orchestrator::{
    AttemptMode, CheckpointVersion, ClaimedTask, FinishOutcome, LeaseProof, SteerUpdate,
    SteeringRecord, TaskAttempt, TaskLease, WaitRequest,
};
pub use receiver::{EffectReceiver, ReadBack, ReadBackMode, ReceiverError, SqliteEffectReceiver};
