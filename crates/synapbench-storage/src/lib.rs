//! SQLite storage, migrations, atomic state/event persistence, replay cursors
//! and journal-based recovery for the SynapBench foundation.

pub mod db;
pub mod error;
pub mod migrations;
pub mod receiver;

pub use db::{
    Checkpoint, Database, JournalEntry, JournalState, NewEffect, RecoveryOutcome, ReplayOutcome,
    Task, Transition,
};
pub use error::StorageError;
pub use migrations::{AppliedMigration, MIGRATIONS};
pub use receiver::{EffectReceiver, ReadBack, ReadBackMode, SqliteEffectReceiver};
