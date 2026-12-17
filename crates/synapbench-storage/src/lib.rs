//! SQLite storage, migrations, atomic state/event persistence, replay cursors,
//! journal-based recovery and the WP05 orchestrator persistence boundary.

pub mod conflicts;
pub mod db;
pub mod delegation;
pub mod error;
mod evidence;
pub mod migrations;
pub mod orchestrator;
pub mod receiver;

pub use conflicts::{
    ConflictPromotionDraft, DiscardConflictRequest, MAX_CONFLICT_CANDIDATES, WriteCandidate,
    WriteCandidateInput, WriteConflict, WriteConflictState, conflict_promotion_effect_id,
    conflict_promotion_idem_key,
};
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
