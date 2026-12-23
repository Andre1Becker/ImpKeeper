//! Optional service-owned durable one-time enrollment-token store (runner
//! contract version 20, product API contract version 12). The store keeps one
//! row per token keyed by the lowercase hex SHA-256 hash of the token; raw
//! token values never reach the SQLite file.

use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, params};
use sha2::{Digest, Sha256};
use thiserror::Error;

/// Longest accepted token store path in bytes.
pub const MAX_ENROLLMENT_TOKEN_STORE_PATH_BYTES: usize = 1024;
/// Fixed table name of the durable enrollment-token store.
const TABLE: &str = "enrollment_tokens";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum EnrollmentTokenStoreError {
    #[error("enrollment token store schema")]
    Schema,
    #[error("enrollment token store failed")]
    Failed,
}

/// State counts reported by the admin status route (no token values).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EnrollmentTokenCounts {
    pub pending: u64,
    pub consumed: u64,
    pub revoked: u64,
}

/// Path text rule shared with `synapbench serve`: valid UTF-8, non-empty, at
/// most 1024 bytes and free of control characters.
pub fn validate_enrollment_token_store_path(path: &Path) -> bool {
    path.to_str().is_some_and(|text| {
        !text.is_empty()
            && text.len() <= MAX_ENROLLMENT_TOKEN_STORE_PATH_BYTES
            && !text.chars().any(char::is_control)
    })
}

/// Lowercase hex SHA-256 of a raw enrollment token; only this hash is stored.
pub fn enrollment_token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Durable one-time enrollment-token store backed by one dedicated SQLite file.
pub struct EnrollmentTokenStore {
    conn: Mutex<Connection>,
}

impl EnrollmentTokenStore {
    /// Open or create the store file (mode 0600, regular non-symlink file with
    /// an existing parent directory) and fail closed on a drifted schema. A new
    /// file is created with `create_new`, mode 0600 and `O_NOFOLLOW`; an
    /// existing non-empty file is opened with `SQLITE_OPEN_NOFOLLOW` and its
    /// schema validated before the table is created or its mode narrowed.
    pub fn open(path: &Path) -> Result<Self, EnrollmentTokenStoreError> {
        let existing = match std::fs::symlink_metadata(path) {
            Ok(metadata) => {
                if !metadata.file_type().is_file() {
                    return Err(EnrollmentTokenStoreError::Failed);
                }
                Some(metadata)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err(EnrollmentTokenStoreError::Failed),
        };
        let create_schema = match existing {
            Some(metadata) => metadata.len() == 0,
            None => {
                let parent = path
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                if !parent.is_dir() {
                    return Err(EnrollmentTokenStoreError::Failed);
                }
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .custom_flags(libc::O_NOFOLLOW)
                    .open(path)
                    .map_err(|_| EnrollmentTokenStoreError::Failed)?;
                true
            }
        };
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let conn = Connection::open_with_flags(path, flags)
            .map_err(|_| EnrollmentTokenStoreError::Failed)?;
        conn.busy_timeout(Duration::from_millis(5000))
            .map_err(|_| EnrollmentTokenStoreError::Failed)?;
        if create_schema {
            conn.execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS {TABLE} (
                    token_hash TEXT PRIMARY KEY,
                    state TEXT NOT NULL CHECK (state IN ('pending', 'consumed', 'revoked')),
                    created_at INTEGER NOT NULL,
                    state_changed_at INTEGER NOT NULL
                ) STRICT;"
            ))
            .map_err(|_| EnrollmentTokenStoreError::Failed)?;
        }
        validate_schema(&conn)?;
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .map_err(|_| EnrollmentTokenStoreError::Failed)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Import the configured bootstrap token as pending only when its hash is
    /// unknown (a consumed or revoked hash stays as recorded across restarts).
    pub fn import_pending_if_unknown(
        &self,
        token: &str,
        now: i64,
    ) -> Result<bool, EnrollmentTokenStoreError> {
        let conn = self.conn.lock().expect("enrollment store lock");
        let changed = conn
            .execute(
                &format!(
                    "INSERT OR IGNORE INTO {TABLE}
                     (token_hash, state, created_at, state_changed_at)
                     VALUES (?1, 'pending', ?2, ?2)"
                ),
                params![enrollment_token_hash(token), now],
            )
            .map_err(|_| EnrollmentTokenStoreError::Failed)?;
        Ok(changed == 1)
    }

    /// Persist a freshly issued token as pending. A duplicate hash is refused.
    pub fn insert_pending(&self, token: &str, now: i64) -> Result<(), EnrollmentTokenStoreError> {
        let conn = self.conn.lock().expect("enrollment store lock");
        conn.execute(
            &format!(
                "INSERT INTO {TABLE}
                 (token_hash, state, created_at, state_changed_at)
                 VALUES (?1, 'pending', ?2, ?2)"
            ),
            params![enrollment_token_hash(token), now],
        )
        .map_err(|_| EnrollmentTokenStoreError::Failed)?;
        Ok(())
    }

    /// Atomically consume one pending token; `false` means the token is
    /// unknown, already consumed or revoked, or another request won the race.
    pub fn consume(&self, token: &str, now: i64) -> Result<bool, EnrollmentTokenStoreError> {
        let conn = self.conn.lock().expect("enrollment store lock");
        let changed = conn
            .execute(
                &format!(
                    "UPDATE {TABLE}
                     SET state = 'consumed', state_changed_at = ?2
                     WHERE token_hash = ?1 AND state = 'pending'"
                ),
                params![enrollment_token_hash(token), now],
            )
            .map_err(|_| EnrollmentTokenStoreError::Failed)?;
        Ok(changed == 1)
    }

    /// Atomically revoke every pending token and record one fresh pending
    /// token in a single immediate transaction: either both changes commit or
    /// neither does, and concurrent reissues/issuances serialize across threads
    /// (mutex) and processes (SQLite write lock).
    pub fn reissue_pending(&self, token: &str, now: i64) -> Result<u64, EnrollmentTokenStoreError> {
        let mut conn = self.conn.lock().expect("enrollment store lock");
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| EnrollmentTokenStoreError::Failed)?;
        let revoked = tx
            .execute(
                &format!(
                    "UPDATE {TABLE}
                     SET state = 'revoked', state_changed_at = ?1
                     WHERE state = 'pending'"
                ),
                params![now],
            )
            .map_err(|_| EnrollmentTokenStoreError::Failed)?;
        tx.execute(
            &format!(
                "INSERT INTO {TABLE}
                 (token_hash, state, created_at, state_changed_at)
                 VALUES (?1, 'pending', ?2, ?2)"
            ),
            params![enrollment_token_hash(token), now],
        )
        .map_err(|_| EnrollmentTokenStoreError::Failed)?;
        tx.commit().map_err(|_| EnrollmentTokenStoreError::Failed)?;
        Ok(revoked as u64)
    }

    /// Revoke every pending token; returns how many pending rows were revoked.
    pub fn revoke_pending(&self, now: i64) -> Result<u64, EnrollmentTokenStoreError> {
        let conn = self.conn.lock().expect("enrollment store lock");
        let changed = conn
            .execute(
                &format!(
                    "UPDATE {TABLE}
                     SET state = 'revoked', state_changed_at = ?1
                     WHERE state = 'pending'"
                ),
                params![now],
            )
            .map_err(|_| EnrollmentTokenStoreError::Failed)?;
        Ok(changed as u64)
    }

    /// State counts without token values.
    pub fn counts(&self) -> Result<EnrollmentTokenCounts, EnrollmentTokenStoreError> {
        let conn = self.conn.lock().expect("enrollment store lock");
        let mut stmt = conn
            .prepare(&format!(
                "SELECT state, COUNT(*) FROM {TABLE} GROUP BY state"
            ))
            .map_err(|_| EnrollmentTokenStoreError::Failed)?;
        let rows = stmt
            .query_map([], |row| {
                let state: String = row.get(0)?;
                let count: i64 = row.get(1)?;
                Ok((state, count))
            })
            .map_err(|_| EnrollmentTokenStoreError::Failed)?;
        let mut counts = EnrollmentTokenCounts::default();
        for row in rows {
            let (state, count) = row.map_err(|_| EnrollmentTokenStoreError::Failed)?;
            let count = count.max(0) as u64;
            match state.as_str() {
                "pending" => counts.pending = count,
                "consumed" => counts.consumed = count,
                "revoked" => counts.revoked = count,
                _ => return Err(EnrollmentTokenStoreError::Schema),
            }
        }
        Ok(counts)
    }
}

fn validate_schema(conn: &Connection) -> Result<(), EnrollmentTokenStoreError> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({TABLE})"))
        .map_err(|_| EnrollmentTokenStoreError::Schema)?;
    let columns = stmt
        .query_map([], |row| {
            let name: String = row.get(1)?;
            let kind: String = row.get(2)?;
            let not_null: i64 = row.get(3)?;
            let primary_key: i64 = row.get(5)?;
            Ok((name, kind, not_null != 0, primary_key != 0))
        })
        .map_err(|_| EnrollmentTokenStoreError::Schema)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| EnrollmentTokenStoreError::Schema)?;
    let expected = [
        ("token_hash".to_string(), "TEXT".to_string(), true, true),
        ("state".to_string(), "TEXT".to_string(), true, false),
        ("created_at".to_string(), "INTEGER".to_string(), true, false),
        (
            "state_changed_at".to_string(),
            "INTEGER".to_string(),
            true,
            false,
        ),
    ];
    if columns != expected {
        return Err(EnrollmentTokenStoreError::Schema);
    }
    let sql: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![TABLE],
            |row| row.get(0),
        )
        .map_err(|_| EnrollmentTokenStoreError::Schema)?;
    if !sql.trim_end().ends_with("STRICT") {
        return Err(EnrollmentTokenStoreError::Schema);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn store_persists_only_hashed_tokens_and_counts_states() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("enroll-store.sqlite");
        let token = "store-token-fixture-0001";
        {
            let store = EnrollmentTokenStore::open(&path).expect("open");
            assert!(store.import_pending_if_unknown(token, 100).expect("import"));
            assert!(
                !store
                    .import_pending_if_unknown(token, 101)
                    .expect("second import")
            );
            assert_eq!(
                store.counts().expect("counts"),
                EnrollmentTokenCounts {
                    pending: 1,
                    consumed: 0,
                    revoked: 0
                }
            );
        }
        let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let raw = fs::read(&path).expect("bytes");
        assert!(
            !raw.windows(token.len())
                .any(|window| window == token.as_bytes()),
            "raw token value must not appear in the store file"
        );
        let hash = enrollment_token_hash(token);
        assert!(
            raw.windows(hash.len())
                .any(|window| window == hash.as_bytes()),
            "token hash should be stored"
        );

        {
            let store = EnrollmentTokenStore::open(&path).expect("reopen");
            assert!(store.consume(token, 200).expect("consume"));
            assert!(!store.consume(token, 201).expect("second consume"));
            assert!(
                !store
                    .import_pending_if_unknown(token, 202)
                    .expect("import consumed")
            );
            assert_eq!(
                store.counts().expect("counts"),
                EnrollmentTokenCounts {
                    pending: 0,
                    consumed: 1,
                    revoked: 0
                }
            );
        }
        {
            let store = EnrollmentTokenStore::open(&path).expect("reopen again");
            let fresh = "enroll-ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
            store.insert_pending(fresh, 300).expect("insert");
            assert_eq!(store.revoke_pending(301).expect("revoke"), 1);
            assert!(!store.consume(fresh, 302).expect("revoked consume"));
            assert_eq!(
                store.counts().expect("counts"),
                EnrollmentTokenCounts {
                    pending: 0,
                    consumed: 1,
                    revoked: 1
                }
            );
        }
        {
            // Reissue revokes pending rows and inserts the replacement atomically.
            let store = EnrollmentTokenStore::open(&path).expect("reopen for reissue");
            let old_pending =
                "enroll-1111111111111111111111111111111111111111111111111111111111111111";
            let replacement =
                "enroll-2222222222222222222222222222222222222222222222222222222222222222";
            store.insert_pending(old_pending, 400).expect("pending");
            assert_eq!(store.reissue_pending(replacement, 401).expect("reissue"), 1);
            assert!(!store.consume(old_pending, 402).expect("revoked pending"));
            assert!(store.consume(replacement, 403).expect("new token consumes"));
            assert_eq!(
                store.counts().expect("counts"),
                EnrollmentTokenCounts {
                    pending: 0,
                    consumed: 2,
                    revoked: 2
                }
            );
        }
        {
            // A failing insert rolls back the revoke half of the transaction.
            let store = EnrollmentTokenStore::open(&path).expect("reopen for rollback");
            let keep_pending =
                "enroll-3333333333333333333333333333333333333333333333333333333333333333";
            store.insert_pending(keep_pending, 500).expect("pending");
            let trigger = Connection::open(&path).expect("trigger conn");
            trigger
                .execute_batch(
                    "CREATE TRIGGER fail_reissue_insert BEFORE INSERT ON enrollment_tokens
                     BEGIN SELECT RAISE(ABORT, 'injected'); END;",
                )
                .expect("trigger");
            let blocked = "enroll-4444444444444444444444444444444444444444444444444444444444444444";
            assert_eq!(
                store.reissue_pending(blocked, 501).err(),
                Some(EnrollmentTokenStoreError::Failed)
            );
            trigger
                .execute_batch("DROP TRIGGER fail_reissue_insert;")
                .expect("drop trigger");
            assert!(
                store.consume(keep_pending, 502).expect("still pending"),
                "failed reissue must not revoke the pending token"
            );
            assert_eq!(
                store.counts().expect("counts"),
                EnrollmentTokenCounts {
                    pending: 0,
                    consumed: 3,
                    revoked: 2
                }
            );
        }
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn store_refuses_symlinks_directories_monitor_and_drifted_schema() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing_parent = dir.path().join("missing").join("store.sqlite");
        assert_eq!(
            EnrollmentTokenStore::open(&missing_parent).err(),
            Some(EnrollmentTokenStoreError::Failed)
        );
        let directory = dir.path().join("dir");
        fs::create_dir(&directory).expect("dir");
        assert_eq!(
            EnrollmentTokenStore::open(&directory).err(),
            Some(EnrollmentTokenStoreError::Failed)
        );
        let target = dir.path().join("target.sqlite");
        fs::write(&target, "untouched").expect("target");
        let link = dir.path().join("link.sqlite");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        assert_eq!(
            EnrollmentTokenStore::open(&link).err(),
            Some(EnrollmentTokenStoreError::Failed)
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "untouched");

        let drifted = dir.path().join("drifted.sqlite");
        let conn = Connection::open(&drifted).expect("conn");
        conn.execute_batch(
            "CREATE TABLE enrollment_tokens (
                token_hash TEXT PRIMARY KEY,
                state TEXT NOT NULL,
                created_at INTEGER NOT NULL
            ) STRICT;",
        )
        .expect("drifted schema");
        drop(conn);
        assert_eq!(
            EnrollmentTokenStore::open(&drifted).err(),
            Some(EnrollmentTokenStoreError::Schema)
        );

        // An existing non-empty SQLite file without the store table is refused
        // as schema drift and left untouched (no table is added).
        let other = dir.path().join("other.sqlite");
        let conn = Connection::open(&other).expect("other conn");
        conn.execute_batch("CREATE TABLE other (x INTEGER); INSERT INTO other VALUES (1);")
            .expect("other schema");
        drop(conn);
        assert_eq!(
            EnrollmentTokenStore::open(&other).err(),
            Some(EnrollmentTokenStoreError::Schema)
        );
        let conn = Connection::open(&other).expect("reopen other");
        let tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .expect("prepare")
            .query_map([], |row| row.get(0))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("collect");
        assert_eq!(tables, vec!["other".to_string()]);

        // An existing empty file gets the schema created and mode 0600.
        let empty = dir.path().join("empty.sqlite");
        fs::write(&empty, b"").expect("empty file");
        {
            let store = EnrollmentTokenStore::open(&empty).expect("empty store opens");
            let token = "enroll-5555555555555555555555555555555555555555555555555555555555555555";
            assert!(store.import_pending_if_unknown(token, 10).expect("import"));
        }
        let mode = fs::metadata(&empty).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}
