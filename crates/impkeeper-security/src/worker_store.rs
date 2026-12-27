//! Worker-node identities and pairing codes (ADR 0173, ADR 0175). They live
//! in their own tables of the session store file, which no owner route reads.

use impkeeper_core::ids::{RandomSource, SystemRandom};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use subtle::ConstantTimeEq;

use crate::session_store::{SessionStore, SessionStoreError, token_hash};

/// Lifetime of a pairing code.
pub const PAIRING_CODE_TTL_SECONDS: i64 = 600;
/// Time the owner has to confirm a waiting worker.
pub const WORKER_CONFIRM_TTL_SECONDS: i64 = 600;
/// Wrong codes, from any peer, that invalidate the active code.
pub const PAIRING_CODE_MAX_FAILURES: i64 = 5;
/// Crockford Base32: no I, L, O or U.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_CHARS: usize = 8;

const SCHEMA: &str = "BEGIN IMMEDIATE;
    CREATE TABLE IF NOT EXISTS worker_nodes (
        worker_id TEXT PRIMARY KEY,
        credential_hash TEXT NOT NULL UNIQUE,
        name TEXT NOT NULL,
        kind TEXT NOT NULL,
        source_address TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        state TEXT NOT NULL CHECK (state IN ('pending', 'confirmed', 'revoked')),
        last_status TEXT,
        last_seen_at INTEGER
    ) STRICT;
    CREATE TABLE IF NOT EXISTS worker_pairing_code (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        code_hash TEXT NOT NULL,
        expires_at INTEGER NOT NULL,
        failures INTEGER NOT NULL
    ) STRICT;
    COMMIT;";

const WORKER_COLUMNS: &str = "worker_id, credential_hash, name, kind, source_address, \
     created_at, state, last_status, last_seen_at";

/// The stored definitions, which carry STRICT, UNIQUE and CHECK.
fn table_definitions(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    conn.prepare(
        "SELECT sql FROM sqlite_master
         WHERE name IN ('worker_nodes', 'worker_pairing_code') ORDER BY name",
    )?
    .query_map([], |row| row.get(0))?
    .collect()
}

/// Add the worker tables to a validated session store and refuse any other
/// definition of them.
pub(crate) fn ensure_schema(conn: &Connection) -> Result<(), SessionStoreError> {
    conn.execute_batch(SCHEMA)
        .map_err(|_| SessionStoreError::Failed)?;
    let expected = Connection::open_in_memory()
        .and_then(|reference| {
            reference.execute_batch(SCHEMA)?;
            table_definitions(&reference)
        })
        .map_err(|_| SessionStoreError::Failed)?;
    if table_definitions(conn).map_err(|_| SessionStoreError::Schema)? != expected {
        return Err(SessionStoreError::Schema);
    }
    Ok(())
}

fn random_bytes<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0u8; N];
    SystemRandom.fill(&mut bytes).ok()?;
    Some(bytes)
}

/// A fresh code as `XXXX-XXXX`, 40 uniform bits.
pub fn generate_pairing_code() -> Option<String> {
    let bits = random_bytes::<5>()?
        .iter()
        .fold(0u64, |all, byte| (all << 8) | u64::from(*byte));
    let mut code: String = (0..CODE_CHARS)
        .map(|i| char::from(ALPHABET[(bits >> (35 - 5 * i)) as usize & 31]))
        .collect();
    code.insert(4, '-');
    Some(code)
}

/// The eight characters of a typed code, in any case, with or without the
/// hyphen.
pub fn normalize_pairing_code(typed: &str) -> Option<String> {
    let typed = typed.trim().to_ascii_uppercase();
    let code = match typed.split_once('-') {
        Some((left, right)) if left.len() == 4 => format!("{left}{right}"),
        Some(_) => return None,
        None => typed,
    };
    (code.len() == CODE_CHARS && code.bytes().all(|b| ALPHABET.contains(&b))).then_some(code)
}

/// New random worker id and bearer credential.
pub fn generate_worker_identity() -> Option<(String, String)> {
    Some((
        format!("node-{}", hex::encode(random_bytes::<8>()?)),
        format!("worker-{}", hex::encode(random_bytes::<32>()?)),
    ))
}

/// Name shown in the operator's terminal: 1..=64 printable ASCII characters.
pub fn valid_worker_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.trim() == name
        && name.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

/// Kind of node: one word of 1..=32 characters.
pub fn valid_worker_kind(kind: &str) -> bool {
    (1..=32).contains(&kind.len())
        && kind
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A worker asking to be paired. Only the hash of `credential` is stored.
#[derive(Debug, Clone, Copy)]
pub struct NewWorker<'a> {
    pub worker_id: &'a str,
    pub credential: &'a str,
    pub name: &'a str,
    pub kind: &'a str,
    pub source_address: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerState {
    Pending,
    Confirmed,
    Revoked,
    /// Not confirmed in time.
    Lapsed,
}

impl WorkerState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Confirmed => "confirmed",
            Self::Revoked => "revoked",
            Self::Lapsed => "lapsed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerRecord {
    pub worker_id: String,
    pub name: String,
    pub kind: String,
    pub source_address: String,
    pub created_at: i64,
    pub state: WorkerState,
    pub last_status: Option<String>,
    pub last_seen_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairOutcome {
    Paired,
    /// `invalidated`: this attempt was the last one the active code allowed.
    Refused {
        invalidated: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusOutcome {
    /// Unknown, revoked or lapsed credential.
    Unknown,
    Pending(String),
    Recorded(String),
}

impl SessionStore {
    /// Make `code` the only active pairing code.
    pub fn issue_pairing_code(&self, code: &str, now: i64) -> Result<(), SessionStoreError> {
        let code = normalize_pairing_code(code).ok_or(SessionStoreError::Failed)?;
        self.conn()
            .execute(
                "INSERT OR REPLACE INTO worker_pairing_code VALUES (1, ?1, ?2, 0)",
                params![token_hash(&code), now + PAIRING_CODE_TTL_SECONDS],
            )
            .map(|_| ())
            .map_err(|_| SessionStoreError::Failed)
    }

    /// Spend the active code on `worker`, or count the wrong attempt. One
    /// immediate transaction, so parallel guesses in any process are counted.
    pub fn pair_worker(
        &self,
        typed: &str,
        worker: &NewWorker<'_>,
        now: i64,
    ) -> Result<PairOutcome, SessionStoreError> {
        let fail = |_| SessionStoreError::Failed;
        let mut conn = self.conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(fail)?;
        let active: Option<(String, i64, i64)> = tx
            .query_row(
                "SELECT code_hash, expires_at, failures FROM worker_pairing_code",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(fail)?;
        let Some((code_hash, expires_at, failures)) = active else {
            return Ok(PairOutcome::Refused { invalidated: false });
        };
        let matches = normalize_pairing_code(typed).is_some_and(|code| {
            token_hash(&code)
                .as_bytes()
                .ct_eq(code_hash.as_bytes())
                .into()
        });
        let expired = now >= expires_at;
        let outcome = if !expired && matches {
            tx.execute(
                "INSERT INTO worker_nodes VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', NULL, NULL)",
                params![
                    worker.worker_id,
                    token_hash(worker.credential),
                    worker.name,
                    worker.kind,
                    worker.source_address,
                    now
                ],
            )
            .map_err(fail)?;
            PairOutcome::Paired
        } else {
            PairOutcome::Refused {
                invalidated: !expired && failures + 1 >= PAIRING_CODE_MAX_FAILURES,
            }
        };
        if expired || matches || failures + 1 >= PAIRING_CODE_MAX_FAILURES {
            tx.execute("DELETE FROM worker_pairing_code", [])
                .map_err(fail)?;
        } else {
            tx.execute("UPDATE worker_pairing_code SET failures = failures + 1", [])
                .map_err(fail)?;
        }
        tx.commit().map_err(fail)?;
        Ok(outcome)
    }

    /// Every worker, oldest first.
    pub fn workers(&self, now: i64) -> Result<Vec<WorkerRecord>, SessionStoreError> {
        let fail = |_| SessionStoreError::Failed;
        let conn = self.conn();
        let mut statement = conn
            .prepare(&format!(
                "SELECT {WORKER_COLUMNS} FROM worker_nodes ORDER BY created_at, rowid"
            ))
            .map_err(fail)?;
        let rows = statement
            .query_map([], |row| {
                let created_at: i64 = row.get(5)?;
                let state = match row.get::<_, String>(6)?.as_str() {
                    "confirmed" => WorkerState::Confirmed,
                    "pending" if now < created_at + WORKER_CONFIRM_TTL_SECONDS => {
                        WorkerState::Pending
                    }
                    "pending" => WorkerState::Lapsed,
                    _ => WorkerState::Revoked,
                };
                Ok(WorkerRecord {
                    worker_id: row.get(0)?,
                    name: row.get(2)?,
                    kind: row.get(3)?,
                    source_address: row.get(4)?,
                    created_at,
                    state,
                    last_status: row.get(7)?,
                    last_seen_at: row.get(8)?,
                })
            })
            .map_err(fail)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(fail)
    }

    /// Confirm a waiting worker; `false` when it is unknown, lapsed, revoked
    /// or already confirmed.
    pub fn confirm_worker(&self, worker_id: &str, now: i64) -> Result<bool, SessionStoreError> {
        self.conn()
            .execute(
                "UPDATE worker_nodes SET state = 'confirmed'
                 WHERE worker_id = ?1 AND state = 'pending' AND created_at > ?2",
                params![worker_id, now - WORKER_CONFIRM_TTL_SECONDS],
            )
            .map(|changed| changed == 1)
            .map_err(|_| SessionStoreError::Failed)
    }

    /// Record the status of a confirmed worker.
    pub fn report_worker_status(
        &self,
        credential: &str,
        status: &str,
        now: i64,
    ) -> Result<StatusOutcome, SessionStoreError> {
        let fail = |_| SessionStoreError::Failed;
        let hash = token_hash(credential);
        let conn = self.conn();
        let recorded: Option<String> = conn
            .query_row(
                "UPDATE worker_nodes SET last_status = ?2, last_seen_at = ?3
                 WHERE credential_hash = ?1 AND state = 'confirmed' RETURNING worker_id",
                params![hash, status, now],
                |row| row.get(0),
            )
            .optional()
            .map_err(fail)?;
        if let Some(worker_id) = recorded {
            return Ok(StatusOutcome::Recorded(worker_id));
        }
        let waiting: Option<String> = conn
            .query_row(
                "SELECT worker_id FROM worker_nodes
                 WHERE credential_hash = ?1 AND state = 'pending' AND created_at > ?2",
                params![hash, now - WORKER_CONFIRM_TTL_SECONDS],
                |row| row.get(0),
            )
            .optional()
            .map_err(fail)?;
        Ok(waiting.map_or(StatusOutcome::Unknown, StatusOutcome::Pending))
    }

    /// Revoke one worker; `false` when the id is unknown.
    pub fn revoke_worker(&self, worker_id: &str) -> Result<bool, SessionStoreError> {
        self.conn()
            .execute(
                "UPDATE worker_nodes SET state = 'revoked' WHERE worker_id = ?1",
                params![worker_id],
            )
            .map(|changed| changed == 1)
            .map_err(|_| SessionStoreError::Failed)
    }

    /// Drop the active code and revoke every worker; returns how many.
    pub fn revoke_all_workers(&self) -> Result<u64, SessionStoreError> {
        let fail = |_| SessionStoreError::Failed;
        let mut conn = self.conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(fail)?;
        tx.execute("DELETE FROM worker_pairing_code", [])
            .map_err(fail)?;
        let changed = tx
            .execute(
                "UPDATE worker_nodes SET state = 'revoked' WHERE state != 'revoked'",
                [],
            )
            .map_err(fail)?;
        tx.commit().map_err(fail)?;
        Ok(changed as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000;

    fn new_worker<'a>(id: &'a str, credential: &'a str) -> NewWorker<'a> {
        NewWorker {
            worker_id: id,
            credential,
            name: "build box",
            kind: "agent",
            source_address: "192.0.2.7",
        }
    }

    fn store() -> SessionStore {
        SessionStore::in_memory().expect("store")
    }

    #[test]
    fn codes_are_eight_crockford_characters_read_case_insensitively() {
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..200 {
            let code = generate_pairing_code().expect("code");
            assert_eq!(code.len(), 9, "{code}");
            assert_eq!(&code[4..5], "-");
            for c in code.chars().filter(|c| *c != '-') {
                assert!("0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(c), "{code}");
            }
            seen.insert(code);
        }
        assert_eq!(seen.len(), 200);
        for typed in ["ABCD-2345", "abcd-2345", "abcd2345", " ABCD-2345\n"] {
            assert_eq!(normalize_pairing_code(typed).as_deref(), Some("ABCD2345"));
        }
        for bad in [
            "",
            "ABCD-234",
            "ABCD-23456",
            "ABC-D2345",
            "ABCD-234U",
            "ABCD 2345",
        ] {
            assert_eq!(normalize_pairing_code(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_code_pairs_once_expires_and_is_replaced_by_the_next() {
        let store = store();
        let refused = PairOutcome::Refused { invalidated: false };
        store.issue_pairing_code("AAAA-AAAA", NOW).unwrap();
        store.issue_pairing_code("BBBB-BBBB", NOW).unwrap();
        // Replaced: the first code is now just a wrong code.
        let pair = |code: &str, id: &str, now: i64| {
            store.pair_worker(code, &new_worker(id, id), now).unwrap()
        };
        assert_eq!(pair("AAAA-AAAA", "worker-1", NOW), refused);
        assert_eq!(pair("bbbbbbbb", "worker-1", NOW), PairOutcome::Paired);
        assert_eq!(pair("BBBB-BBBB", "worker-2", NOW), refused);
        store.issue_pairing_code("CCCC-CCCC", NOW).unwrap();
        assert_eq!(
            pair("CCCC-CCCC", "worker-2", NOW + PAIRING_CODE_TTL_SECONDS),
            refused
        );
        store.issue_pairing_code("DDDD-DDDD", NOW).unwrap();
        assert_eq!(
            pair("DDDD-DDDD", "worker-2", NOW + PAIRING_CODE_TTL_SECONDS - 1),
            PairOutcome::Paired
        );
        assert_eq!(store.workers(NOW).unwrap().len(), 2);
    }

    #[test]
    fn the_fifth_wrong_code_invalidates_the_active_code_across_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions.sqlite");
        let first = SessionStore::open(&path).unwrap();
        first.issue_pairing_code("AAAA-AAAA", NOW).unwrap();
        let worker = new_worker("worker-1", "worker-credential-1");
        for wrong in ["BBBB-BBBB", "not a code", "CCCC-CCCC", "DDDD-DDDD"] {
            assert_eq!(
                first.pair_worker(wrong, &worker, NOW).unwrap(),
                PairOutcome::Refused { invalidated: false }
            );
        }
        drop(first);
        let store = SessionStore::open(&path).unwrap();
        assert_eq!(
            store.pair_worker("EEEE-EEEE", &worker, NOW).unwrap(),
            PairOutcome::Refused { invalidated: true }
        );
        assert_eq!(
            store.pair_worker("AAAA-AAAA", &worker, NOW).unwrap(),
            PairOutcome::Refused { invalidated: false }
        );
        assert!(store.workers(NOW).unwrap().is_empty());
        // A new code starts with a fresh count.
        store.issue_pairing_code("FFFF-FFFF", NOW).unwrap();
        for _ in 0..4 {
            store.pair_worker("BBBB-BBBB", &worker, NOW).unwrap();
        }
        assert_eq!(
            store.pair_worker("FFFF-FFFF", &worker, NOW).unwrap(),
            PairOutcome::Paired
        );
    }

    #[test]
    fn a_worker_reports_status_only_between_confirmation_and_revocation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions.sqlite");
        let store = SessionStore::open(&path).unwrap();
        store.issue_pairing_code("AAAA-AAAA", NOW).unwrap();
        let credential = "worker-raw-credential-value";
        store
            .pair_worker("AAAA-AAAA", &new_worker("worker-1", credential), NOW)
            .unwrap();
        let report = |now| store.report_worker_status(credential, "idle", now).unwrap();
        assert_eq!(report(NOW), StatusOutcome::Pending("worker-1".into()));
        assert!(!store.confirm_worker("worker-9", NOW).unwrap());
        assert!(store.confirm_worker("worker-1", NOW).unwrap());
        assert!(!store.confirm_worker("worker-1", NOW).unwrap());
        // Confirmed workers do not lapse.
        assert_eq!(
            report(NOW + 10_000),
            StatusOutcome::Recorded("worker-1".into())
        );
        let worker = store.workers(NOW + 10_000).unwrap().remove(0);
        assert_eq!(worker.state, WorkerState::Confirmed);
        assert_eq!(worker.last_status.as_deref(), Some("idle"));
        assert_eq!(worker.last_seen_at, Some(NOW + 10_000));
        assert_eq!(worker.source_address, "192.0.2.7");
        // A worker is never a device session.
        assert!(store.list().unwrap().is_empty());
        assert!(
            store
                .by_token_hash(&token_hash(credential))
                .unwrap()
                .is_none()
        );
        assert!(store.revoke_worker("worker-1").unwrap());
        assert!(!store.revoke_worker("worker-9").unwrap());
        assert_eq!(report(NOW), StatusOutcome::Unknown);
        assert!(!store.confirm_worker("worker-1", NOW).unwrap());
        let bytes = std::fs::read(&path).unwrap();
        for secret in [credential, "AAAA-AAAA", "AAAAAAAA"] {
            assert!(!bytes.windows(secret.len()).any(|w| w == secret.as_bytes()));
        }
    }

    #[test]
    fn an_unconfirmed_request_lapses_and_containment_removes_code_and_workers() {
        let store = store();
        store.issue_pairing_code("AAAA-AAAA", NOW).unwrap();
        store
            .pair_worker("AAAA-AAAA", &new_worker("worker-1", "cred-1"), NOW)
            .unwrap();
        let late = NOW + WORKER_CONFIRM_TTL_SECONDS;
        assert_eq!(store.workers(late).unwrap()[0].state, WorkerState::Lapsed);
        assert!(!store.confirm_worker("worker-1", late).unwrap());
        assert_eq!(
            store.report_worker_status("cred-1", "idle", late).unwrap(),
            StatusOutcome::Unknown
        );
        store.issue_pairing_code("BBBB-BBBB", NOW).unwrap();
        assert_eq!(store.revoke_all_workers().unwrap(), 1);
        assert_eq!(store.revoke_all_workers().unwrap(), 0);
        assert_eq!(
            store
                .pair_worker("BBBB-BBBB", &new_worker("worker-2", "cred-2"), NOW)
                .unwrap(),
            PairOutcome::Refused { invalidated: false }
        );
    }

    #[test]
    fn worker_tables_without_their_constraints_are_refused() {
        for (from, to) in [
            (" UNIQUE", ""),
            (" CHECK (state IN ('pending', 'confirmed', 'revoked'))", ""),
            (" CHECK (id = 1)", ""),
            (") STRICT", ")"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("sessions.sqlite");
            drop(SessionStore::open(&path).unwrap());
            assert!(SCHEMA.contains(from), "{from}");
            Connection::open(&path)
                .unwrap()
                .execute_batch(&format!(
                    "DROP TABLE worker_nodes; DROP TABLE worker_pairing_code; {}",
                    SCHEMA.replace(from, to)
                ))
                .unwrap();
            assert_eq!(
                SessionStore::open(&path).err(),
                Some(SessionStoreError::Schema),
                "{from}"
            );
        }
    }
}
