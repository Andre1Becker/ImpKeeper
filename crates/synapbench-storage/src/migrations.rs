use rusqlite::{Connection, TransactionBehavior};
use serde::Serialize;
use synapbench_core::clock::Clock;

use crate::error::StorageError;

/// Ordered, immutable SQL migrations. Every migration is applied once inside
/// its own transaction and recorded in `schema_migrations`.
pub struct Migration {
    pub version: i64,
    pub name: &'static str,
    pub sql: &'static str,
}

pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "0001_foundation",
        sql: include_str!("../../../migrations/0001_foundation.sql"),
    },
    Migration {
        version: 2,
        name: "0002_security",
        sql: include_str!("../../../migrations/0002_security.sql"),
    },
    Migration {
        version: 3,
        name: "0003_provider_catalog",
        sql: include_str!("../../../migrations/0003_provider_catalog.sql"),
    },
    Migration {
        version: 4,
        name: "0004_orchestrator",
        sql: include_str!("../../../migrations/0004_orchestrator.sql"),
    },
    Migration {
        version: 5,
        name: "0005_steering",
        sql: include_str!("../../../migrations/0005_steering.sql"),
    },
    Migration {
        version: 6,
        name: "0006_delegation",
        sql: include_str!("../../../migrations/0006_delegation.sql"),
    },
    Migration {
        version: 7,
        name: "0007_nested_delegation",
        sql: include_str!("../../../migrations/0007_nested_delegation.sql"),
    },
    Migration {
        version: 8,
        name: "0008_delegation_evidence",
        sql: include_str!("../../../migrations/0008_delegation_evidence.sql"),
    },
    Migration {
        version: 9,
        name: "0009_competing_writes",
        sql: include_str!("../../../migrations/0009_competing_writes.sql"),
    },
    Migration {
        version: 10,
        name: "0010_loop_detection",
        sql: include_str!("../../../migrations/0010_loop_detection.sql"),
    },
    Migration {
        version: 11,
        name: "0011_triggers_scheduler",
        sql: include_str!("../../../migrations/0011_triggers_scheduler.sql"),
    },
    Migration {
        version: 12,
        name: "0012_emergency_stop",
        sql: include_str!("../../../migrations/0012_emergency_stop.sql"),
    },
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppliedMigration {
    pub version: i64,
    pub name: String,
}

pub fn latest_version() -> i64 {
    MIGRATIONS.iter().map(|m| m.version).max().unwrap_or(0)
}

pub fn apply(
    conn: &mut Connection,
    clock: &dyn Clock,
) -> Result<Vec<AppliedMigration>, StorageError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at INTEGER NOT NULL
        );",
    )?;

    let mut applied_versions: Vec<i64> = {
        let mut stmt = conn.prepare("SELECT version FROM schema_migrations")?;
        let rows = stmt.query_map([], |row| row.get::<_, i64>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    applied_versions.sort_unstable();

    let mut applied = Vec::new();
    for migration in MIGRATIONS {
        if applied_versions.contains(&migration.version) {
            continue;
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(migration.sql)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
            rusqlite::params![migration.version, migration.name, clock.now_unix_seconds()],
        )?;
        tx.commit()?;
        applied.push(AppliedMigration {
            version: migration.version,
            name: migration.name.to_string(),
        });
    }
    Ok(applied)
}

pub fn current_version(conn: &Connection) -> Result<i64, StorageError> {
    Ok(conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get::<_, i64>(0),
    )?)
}
