use impkeeper_core::clock::Clock;
use rusqlite::{Connection, TransactionBehavior};
use serde::Serialize;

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
    Migration {
        version: 13,
        name: "0013_session_handover",
        sql: include_str!("../../../migrations/0013_session_handover.sql"),
    },
    Migration {
        version: 14,
        name: "0014_eta",
        sql: include_str!("../../../migrations/0014_eta.sql"),
    },
    Migration {
        version: 15,
        name: "0015_quota_failover",
        sql: include_str!("../../../migrations/0015_quota_failover.sql"),
    },
    Migration {
        version: 16,
        name: "0016_route_scope_policy",
        sql: include_str!("../../../migrations/0016_route_scope_policy.sql"),
    },
    Migration {
        version: 17,
        name: "0017_route_health_clock",
        sql: include_str!("../../../migrations/0017_route_health_clock.sql"),
    },
    Migration {
        version: 18,
        name: "0018_context_engine",
        sql: include_str!("../../../migrations/0018_context_engine.sql"),
    },
    Migration {
        version: 19,
        name: "0019_context_profiles",
        sql: include_str!("../../../migrations/0019_context_profiles.sql"),
    },
    Migration {
        version: 20,
        name: "0020_context_inspector_cache",
        sql: include_str!("../../../migrations/0020_context_inspector_cache.sql"),
    },
    Migration {
        version: 21,
        name: "0021_project_knowledge",
        sql: include_str!("../../../migrations/0021_project_knowledge.sql"),
    },
    Migration {
        version: 22,
        name: "0022_knowledge_branch_scopes",
        sql: include_str!("../../../migrations/0022_knowledge_branch_scopes.sql"),
    },
    Migration {
        version: 23,
        name: "0023_knowledge_memory_lifecycle",
        sql: include_str!("../../../migrations/0023_knowledge_memory_lifecycle.sql"),
    },
    Migration {
        version: 24,
        name: "0024_knowledge_retention_boundary",
        sql: include_str!("../../../migrations/0024_knowledge_retention_boundary.sql"),
    },
    Migration {
        version: 25,
        name: "0025_knowledge_telemetry",
        sql: include_str!("../../../migrations/0025_knowledge_telemetry.sql"),
    },
    Migration {
        version: 26,
        name: "0026_extensions",
        sql: include_str!("../../../migrations/0026_extensions.sql"),
    },
    Migration {
        version: 27,
        name: "0027_extension_lockfile",
        sql: include_str!("../../../migrations/0027_extension_lockfile.sql"),
    },
    Migration {
        version: 28,
        name: "0028_extension_workers",
        sql: include_str!("../../../migrations/0028_extension_workers.sql"),
    },
    Migration {
        version: 29,
        name: "0029_extension_hooks_workflows",
        sql: include_str!("../../../migrations/0029_extension_hooks_workflows.sql"),
    },
    Migration {
        version: 30,
        name: "0030_extension_provenance_telemetry",
        sql: include_str!("../../../migrations/0030_extension_provenance_telemetry.sql"),
    },
    Migration {
        version: 31,
        name: "0031_activity_achievements",
        sql: include_str!("../../../migrations/0031_activity_achievements.sql"),
    },
    Migration {
        version: 32,
        name: "0032_drift_stagnation",
        sql: include_str!("../../../migrations/0032_drift_stagnation.sql"),
    },
    Migration {
        version: 33,
        name: "0033_approval_store",
        sql: include_str!("../../../migrations/0033_approval_store.sql"),
    },
    Migration {
        version: 34,
        name: "0034_plan_quota_window_label",
        sql: include_str!("../../../migrations/0034_plan_quota_window_label.sql"),
    },
    Migration {
        version: 35,
        name: "0035_telemetry_retention",
        sql: include_str!("../../../migrations/0035_telemetry_retention.sql"),
    },
    Migration {
        version: 36,
        name: "0036_resource_leases",
        sql: include_str!("../../../migrations/0036_resource_leases.sql"),
    },
    Migration {
        version: 37,
        name: "0037_task_impact_budget",
        sql: include_str!("../../../migrations/0037_task_impact_budget.sql"),
    },
    Migration {
        version: 38,
        name: "0038_task_forks",
        sql: include_str!("../../../migrations/0038_task_forks.sql"),
    },
    Migration {
        version: 39,
        name: "0039_result_conflicts",
        sql: include_str!("../../../migrations/0039_result_conflicts.sql"),
    },
    Migration {
        version: 40,
        name: "0040_compression_signals",
        sql: include_str!("../../../migrations/0040_compression_signals.sql"),
    },
    Migration {
        version: 41,
        name: "0041_task_file_changes",
        sql: include_str!("../../../migrations/0041_task_file_changes.sql"),
    },
    Migration {
        version: 42,
        name: "0042_project_registry",
        sql: include_str!("../../../migrations/0042_project_registry.sql"),
    },
    Migration {
        version: 43,
        name: "0043_conversations",
        sql: include_str!("../../../migrations/0043_conversations.sql"),
    },
    Migration {
        version: 44,
        name: "0044_conversation_tasks",
        sql: include_str!("../../../migrations/0044_conversation_tasks.sql"),
    },
    Migration {
        version: 45,
        name: "0045_conversation_proposals",
        sql: include_str!("../../../migrations/0045_conversation_proposals.sql"),
    },
    Migration {
        version: 46,
        name: "0046_setup_record",
        sql: include_str!("../../../migrations/0046_setup_record.sql"),
    },
    Migration {
        version: 47,
        name: "0047_project_indexing",
        sql: include_str!("../../../migrations/0047_project_indexing.sql"),
    },
    Migration {
        version: 48,
        name: "0048_autonomy_overrides",
        sql: include_str!("../../../migrations/0048_autonomy_overrides.sql"),
    },
    Migration {
        version: 49,
        name: "0049_provider_disclosure",
        sql: include_str!("../../../migrations/0049_provider_disclosure.sql"),
    },
    Migration {
        version: 50,
        name: "0050_knowledge_experience",
        sql: include_str!("../../../migrations/0050_knowledge_experience.sql"),
    },
    Migration {
        version: 51,
        name: "0051_telemetry_retention_schedule",
        sql: include_str!("../../../migrations/0051_telemetry_retention_schedule.sql"),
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
    // Schema-13 rebuilds `task_attempts` while `task_delegations` references
    // its `(task_id, attempt_number)` key. SQLite requires foreign-key
    // enforcement to be off outside the migration transaction for that
    // rebuild; integrity is re-validated before returning.
    let foreign_keys: i64 = conn.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
    if foreign_keys != 0 {
        conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
    }
    let result = apply_pending(conn, clock);
    if foreign_keys != 0 {
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    }
    let applied = result?;
    if foreign_keys != 0 {
        let violation = {
            let mut stmt = conn.prepare("PRAGMA foreign_key_check")?;
            let mut rows = stmt.query([])?;
            rows.next()?.is_some()
        };
        if violation {
            return Err(StorageError::InvalidInput(
                "migration_foreign_key_violation".into(),
            ));
        }
    }
    Ok(applied)
}

fn apply_pending(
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
        // A separate opener may have applied this migration after our scan.
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE version = ?1)",
            [migration.version],
            |row| row.get::<_, bool>(0),
        )? {
            continue;
        }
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
