use std::cell::Cell;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use thiserror::Error;

/// Outcome of asking the external effect receiver what actually happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadBack {
    Applied { receipt: Value },
    NotApplied,
    Unavailable,
    Ambiguous,
}

#[derive(Debug, Error)]
pub enum ReceiverError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("receiver rejected dispatch: {0}")]
    Rejected(String),
}

/// Boundary for a simulated or real external effect system. The idempotency
/// key is stable across retries; dispatch must deduplicate on it.
///
/// Task journal recovery calls `read_back` and any retry `dispatch` while
/// holding the runtime database's SQLite writer lock for one journal row.
/// Implementations must bound their own callback duration (including I/O)
/// and must not re-enter the runtime database or wait on work that needs its
/// writer lock. The SQLite busy timeout is not a callback deadline.
pub trait EffectReceiver {
    fn dispatch(
        &mut self,
        idem_key: &str,
        effect_id: &str,
        payload_json: &str,
    ) -> Result<Value, ReceiverError>;

    fn read_back(&self, idem_key: &str) -> ReadBack;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadBackMode {
    /// The receiver answers authoritatively from its own durable state.
    Authoritative,
    /// The receiver cannot provide an authoritative answer.
    Withheld,
    /// The receiver answer is ambiguous.
    Ambiguous,
}

/// Durable fixture receiver stored in a separate SQLite database from the
/// runtime state, so a crash cannot leave local confirmation and the remote
/// effect in the same transaction.
pub struct SqliteEffectReceiver {
    conn: Connection,
    readback_mode: ReadBackMode,
    dispatch_calls: Cell<u64>,
    read_back_calls: Cell<u64>,
}

impl SqliteEffectReceiver {
    pub fn open(path: impl AsRef<Path>, mode: ReadBackMode) -> Result<Self, ReceiverError> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS effect_receiver (
                effect_id TEXT PRIMARY KEY,
                idem_key TEXT UNIQUE NOT NULL,
                payload_json TEXT NOT NULL,
                applied_count INTEGER NOT NULL,
                receipt_json TEXT NOT NULL
            );",
        )?;
        Ok(Self {
            conn,
            readback_mode: mode,
            dispatch_calls: Cell::new(0),
            read_back_calls: Cell::new(0),
        })
    }

    pub fn set_readback_mode(&mut self, mode: ReadBackMode) {
        self.readback_mode = mode;
    }

    pub fn dispatch_calls(&self) -> u64 {
        self.dispatch_calls.get()
    }

    pub fn read_back_calls(&self) -> u64 {
        self.read_back_calls.get()
    }

    pub fn applied_count(&self, idem_key: &str) -> Result<u64, ReceiverError> {
        let count: Option<i64> = self
            .conn
            .query_row(
                "SELECT applied_count FROM effect_receiver WHERE idem_key = ?1",
                params![idem_key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(count.unwrap_or(0) as u64)
    }

    pub fn total_effects(&self) -> Result<u64, ReceiverError> {
        let total: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(applied_count), 0) FROM effect_receiver",
            [],
            |row| row.get(0),
        )?;
        Ok(total as u64)
    }
}

impl EffectReceiver for SqliteEffectReceiver {
    fn dispatch(
        &mut self,
        idem_key: &str,
        effect_id: &str,
        payload_json: &str,
    ) -> Result<Value, ReceiverError> {
        self.dispatch_calls.set(self.dispatch_calls.get() + 1);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(existing) = tx
            .query_row(
                "SELECT receipt_json FROM effect_receiver WHERE idem_key = ?1",
                params![idem_key],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            // Idempotent retry under the same key: return the original receipt
            // without applying the effect a second time.
            let receipt: Value = serde_json::from_str(&existing)?;
            tx.commit()?;
            return Ok(receipt);
        }
        let receipt = json!({
            "effect_id": effect_id,
            "idem_key": idem_key,
            "applied_count": 1
        });
        let receipt_json = serde_json::to_string(&receipt)?;
        tx.execute(
            "INSERT INTO effect_receiver
                (effect_id, idem_key, payload_json, applied_count, receipt_json)
             VALUES (?1, ?2, ?3, 1, ?4)",
            params![effect_id, idem_key, payload_json, receipt_json],
        )?;
        tx.commit()?;
        Ok(receipt)
    }

    fn read_back(&self, idem_key: &str) -> ReadBack {
        self.read_back_calls.set(self.read_back_calls.get() + 1);
        match self.readback_mode {
            ReadBackMode::Withheld => return ReadBack::Unavailable,
            ReadBackMode::Ambiguous => return ReadBack::Ambiguous,
            ReadBackMode::Authoritative => {}
        }
        let receipt: Option<String> = self
            .conn
            .query_row(
                "SELECT receipt_json FROM effect_receiver WHERE idem_key = ?1",
                params![idem_key],
                |row| row.get(0),
            )
            .optional()
            .unwrap_or(None);
        match receipt.and_then(|text| serde_json::from_str::<Value>(&text).ok()) {
            Some(receipt) => ReadBack::Applied { receipt },
            None => ReadBack::NotApplied,
        }
    }
}
