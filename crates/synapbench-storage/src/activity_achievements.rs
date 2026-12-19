//! WP17 first slice: profile-scoped app events, profile-wide achievement
//! unlock persistence, achievement page/notice reads and the read-only
//! deterministic activity office projection.
//!
//! Every schema-31 API is an explicit trusted-host call, fails closed with
//! `activity_achievements_schema` on older, partial or drifted schemas and
//! invokes no provider, model, worker, network or clock beyond the injected
//! clock. Recorded payloads carry bounded tokens and fixed labels only.

use std::collections::BTreeSet;
use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::Value;
use synapbench_core::EVENT_SCHEMA_VERSION;
use synapbench_core::activity_achievements::{
    ACHIEVEMENT_GOALS, ACTIVITY_NOTICE_SCOPE_LABEL, ACTIVITY_NOTICE_STATE_LABEL,
    ACTIVITY_PAYLOAD_LABEL, ACTIVITY_PROJECTION_LABEL, ACTIVITY_REDACTION_LABEL,
    ACTIVITY_SCHEMA_LABEL, AchievementAttemptFact, AchievementFacts, AchievementNoticeState,
    AchievementPage, AchievementUnlockRecord, AppEventRecord, EmergencyActionFact,
    MAX_APP_EVENT_PAGE, OfficeProjection, OfficeProjectionInput, OfficeSlotFact, OfficeSlotState,
    OfficeTaskFact, OwnerInteraction, PersistedUnlock, RestartRecoveryRecord, VerifiedReceiptFact,
    assemble_achievement_page, evaluate_achievement_facts, project_office,
    validate_app_event_record, validate_identity_token,
};
use synapbench_core::clock::Clock;
use synapbench_core::event::{EventEnvelope, EventType};
use synapbench_core::redaction::PayloadRedactor;
use synapbench_core::task::TaskStatus;

use crate::db::Database;
use crate::error::StorageError;
use crate::orchestrator::table_exists;

pub const ACTIVITY_ACHIEVEMENTS_SCHEMA_REASON: &str = ACTIVITY_SCHEMA_LABEL;

const ACTIVITY_TABLES: [&str; 3] = [
    "app_events",
    "achievement_unlocks",
    "achievement_notice_state",
];
const APP_EVENT_COLUMNS: [&str; 6] = [
    "seq",
    "profile_id",
    "type",
    "payload_json",
    "created_at",
    "schema_version",
];
const UNLOCK_COLUMNS: [&str; 3] = ["profile_id", "goal_id", "unlocked_at"];
const NOTICE_COLUMNS: [&str; 3] = ["profile_id", "seen_through_seq", "updated_at"];
const ACTIVITY_TRIGGERS: [(&str, &str); 4] = [
    ("app_events_no_update", "app_events"),
    ("app_events_no_delete", "app_events"),
    ("achievement_unlocks_no_update", "achievement_unlocks"),
    ("achievement_unlocks_no_delete", "achievement_unlocks"),
];

fn activity_label(label: &'static str) -> StorageError {
    StorageError::Activity(label)
}

fn activity_error(error: synapbench_core::activity_achievements::ActivityError) -> StorageError {
    StorageError::Activity(error.label())
}

fn validate_activity_identity(value: &str) -> Result<(), StorageError> {
    validate_identity_token(value).map_err(activity_error)
}

fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>, StorageError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn trigger_exists(conn: &Connection, name: &str, table: &str) -> Result<bool, StorageError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master
         WHERE type = 'trigger' AND name = ?1 AND tbl_name = ?2",
        params![name, table],
        |row| row.get(0),
    )?;
    Ok(count == 1)
}

pub fn has_activity_achievements_schema(conn: &Connection) -> Result<bool, StorageError> {
    let mut present = 0usize;
    for table in ACTIVITY_TABLES {
        if table_exists(conn, table)? {
            present += 1;
        }
    }
    let version: i64 = if table_exists(conn, "schema_migrations")? {
        conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?
    } else {
        0
    };
    if version < 31 {
        return if present == 0 {
            Ok(false)
        } else {
            Err(activity_label(ACTIVITY_SCHEMA_LABEL))
        };
    }
    if present != ACTIVITY_TABLES.len() {
        return Err(activity_label(ACTIVITY_SCHEMA_LABEL));
    }
    let expected: [(&str, &[&str]); 3] = [
        ("app_events", &APP_EVENT_COLUMNS),
        ("achievement_unlocks", &UNLOCK_COLUMNS),
        ("achievement_notice_state", &NOTICE_COLUMNS),
    ];
    for (table, columns) in expected {
        if table_columns(conn, table)? != columns {
            return Err(activity_label(ACTIVITY_SCHEMA_LABEL));
        }
    }
    for (trigger, table) in ACTIVITY_TRIGGERS {
        if !trigger_exists(conn, trigger, table)? {
            return Err(activity_label(ACTIVITY_SCHEMA_LABEL));
        }
    }
    Ok(true)
}

fn require_activity_achievements_schema(conn: &Connection) -> Result<(), StorageError> {
    if !has_activity_achievements_schema(conn)? {
        return Err(activity_label(ACTIVITY_SCHEMA_LABEL));
    }
    Ok(())
}

fn redact_unchanged(
    profile_id: &str,
    payload: &Value,
    redactor: &dyn PayloadRedactor,
) -> Result<(), StorageError> {
    let identity = Value::String(profile_id.to_string());
    let redacted_identity = redactor
        .redact(&identity)
        .map_err(|_| activity_label(ACTIVITY_REDACTION_LABEL))?;
    if redacted_identity != identity {
        return Err(activity_label(ACTIVITY_REDACTION_LABEL));
    }
    let redacted_payload = redactor
        .redact(payload)
        .map_err(|_| activity_label(ACTIVITY_REDACTION_LABEL))?;
    if &redacted_payload != payload {
        return Err(activity_label(ACTIVITY_REDACTION_LABEL));
    }
    Ok(())
}

type AppEventRow = (i64, String, String, String, i64, i64);

fn decode_app_event_row(row: AppEventRow) -> Result<AppEventRecord, StorageError> {
    let (seq, profile_id, type_label, payload_json, created_at, schema_version) = row;
    let event_type =
        EventType::from_str(&type_label).map_err(|_| activity_label(ACTIVITY_PAYLOAD_LABEL))?;
    let payload: Value =
        serde_json::from_str(&payload_json).map_err(|_| activity_label(ACTIVITY_PAYLOAD_LABEL))?;
    let schema_version =
        u32::try_from(schema_version).map_err(|_| activity_label(ACTIVITY_PAYLOAD_LABEL))?;
    let record = AppEventRecord {
        seq,
        profile_id,
        event_type,
        payload,
        created_at,
        schema_version,
    };
    validate_app_event_record(&record).map_err(activity_error)?;
    Ok(record)
}

fn load_app_events(
    conn: &Connection,
    profile_id: &str,
) -> Result<Vec<AppEventRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT seq, profile_id, type, payload_json, created_at, schema_version
         FROM app_events WHERE profile_id = ?1 ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![profile_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
        ))
    })?;
    let mut events = Vec::new();
    for row in rows {
        events.push(decode_app_event_row(row?)?);
    }
    Ok(events)
}

fn append_app_event(
    conn: &mut Connection,
    profile_id: &str,
    event_type: EventType,
    payload: Value,
    now: i64,
) -> Result<AppEventRecord, StorageError> {
    let payload_json = serde_json::to_string(&payload)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT INTO app_events (profile_id, type, payload_json, created_at, schema_version)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            profile_id,
            event_type.as_str(),
            payload_json,
            now,
            i64::from(EVENT_SCHEMA_VERSION)
        ],
    )?;
    let seq = tx.last_insert_rowid();
    let record = AppEventRecord {
        seq,
        profile_id: profile_id.to_string(),
        event_type,
        payload,
        created_at: now,
        schema_version: EVENT_SCHEMA_VERSION,
    };
    validate_app_event_record(&record).map_err(activity_error)?;
    tx.commit()?;
    Ok(record)
}

type ProjectEventRow = (i64, String, String, String, String, i64, i64, i64);

fn decode_project_event_row(
    row: ProjectEventRow,
    label: &'static str,
) -> Result<EventEnvelope, StorageError> {
    let (
        seq,
        project_id,
        task_id,
        type_label,
        payload_json,
        state_version,
        created_at,
        schema_version,
    ) = row;
    let event_type = EventType::from_str(&type_label).map_err(|_| activity_label(label))?;
    let payload: Value = serde_json::from_str(&payload_json).map_err(|_| activity_label(label))?;
    let state_version = u32::try_from(state_version).map_err(|_| activity_label(label))?;
    let schema_version = u32::try_from(schema_version).map_err(|_| activity_label(label))?;
    Ok(EventEnvelope {
        seq,
        project_id,
        task_id,
        event_type,
        payload,
        state_version,
        created_at,
        schema_version,
    })
}

fn load_all_project_events(conn: &Connection) -> Result<Vec<EventEnvelope>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT seq, project_id, task_id, type, payload_json, state_version, created_at, schema_version
         FROM events ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, i64>(6)?,
            row.get::<_, i64>(7)?,
        ))
    })?;
    let mut events = Vec::new();
    for row in rows {
        events.push(decode_project_event_row(row?, ACTIVITY_PAYLOAD_LABEL)?);
    }
    Ok(events)
}

fn load_achievement_facts(
    conn: &Connection,
    profile_id: &str,
) -> Result<AchievementFacts, StorageError> {
    let project_events = load_all_project_events(conn)?;

    let mut attempts_stmt = conn.prepare(
        "SELECT project_id, task_id, attempt_number
         FROM task_attempts ORDER BY project_id ASC, task_id ASC, attempt_number ASC",
    )?;
    let attempts = attempts_stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?
        .map(|row| {
            let (project_id, task_id, attempt_number) = row?;
            let attempt_number = u32::try_from(attempt_number)
                .map_err(|_| activity_label(ACTIVITY_PAYLOAD_LABEL))?;
            Ok(AchievementAttemptFact {
                project_id,
                task_id,
                attempt_number,
            })
        })
        .collect::<Result<Vec<_>, StorageError>>()?;

    let has_receipts = table_exists(conn, "delegation_receipts")?;
    let receipt_count_sql = if has_receipts {
        "(SELECT COUNT(*) FROM delegation_receipts r
          WHERE r.project_id = d.project_id AND r.task_id = d.task_id AND r.slot = d.slot)"
    } else {
        "0"
    };
    let mut slots_stmt = conn.prepare(&format!(
        "SELECT d.task_id, d.slot, d.state, d.started_at, d.finished_at, {receipt_count_sql}
         FROM task_delegations d ORDER BY d.task_id ASC, d.slot ASC"
    ))?;
    let slots = slots_stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, Option<i64>>(4)?,
                row.get::<_, i64>(5)?,
            ))
        })?
        .map(|row| {
            let (task_id, slot, state, started_at, finished_at, receipts) = row?;
            let state = OfficeSlotState::from_label(&state).map_err(activity_error)?;
            let receipts =
                u32::try_from(receipts).map_err(|_| activity_label(ACTIVITY_PAYLOAD_LABEL))?;
            Ok(OfficeSlotFact {
                task_id,
                slot,
                state,
                started_at,
                finished_at,
                receipts,
            })
        })
        .collect::<Result<Vec<_>, StorageError>>()?;

    let verified_receipts = if has_receipts {
        let mut receipt_stmt = conn.prepare(
            "SELECT project_id, task_id, slot, COUNT(*)
             FROM delegation_receipts
             GROUP BY project_id, task_id, slot
             ORDER BY project_id ASC, task_id ASC, slot ASC",
        )?;
        receipt_stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })?
            .map(|row| {
                let (project_id, task_id, slot, criteria) = row?;
                let criteria =
                    u32::try_from(criteria).map_err(|_| activity_label(ACTIVITY_PAYLOAD_LABEL))?;
                Ok(VerifiedReceiptFact {
                    project_id,
                    task_id,
                    slot,
                    criteria,
                })
            })
            .collect::<Result<Vec<_>, StorageError>>()?
    } else {
        Vec::new()
    };

    let mut emergency_stmt = conn
        .prepare("SELECT action, recorded_at FROM emergency_stop_history ORDER BY version ASC")?;
    let emergency_actions = emergency_stmt
        .query_map([], |row| {
            Ok(EmergencyActionFact {
                action: row.get::<_, String>(0)?,
                recorded_at: row.get::<_, i64>(1)?,
            })
        })?
        .collect::<Result<Vec<_>, rusqlite::Error>>()?;

    let app_events = load_app_events(conn, profile_id)?;

    Ok(AchievementFacts {
        project_events,
        attempts,
        slots,
        verified_receipts,
        emergency_actions,
        app_events,
    })
}

fn load_persisted_unlocks(
    conn: &Connection,
    profile_id: &str,
) -> Result<Vec<PersistedUnlock>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT goal_id, unlocked_at FROM achievement_unlocks
         WHERE profile_id = ?1 ORDER BY goal_id ASC",
    )?;
    let rows = stmt.query_map(params![profile_id], |row| {
        Ok(PersistedUnlock {
            goal_id: row.get::<_, String>(0)?,
            unlocked_at: row.get::<_, i64>(1)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn load_seen_through_seq(conn: &Connection, profile_id: &str) -> Result<i64, StorageError> {
    let seen: Option<i64> = conn
        .query_row(
            "SELECT seen_through_seq FROM achievement_notice_state WHERE profile_id = ?1",
            params![profile_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(seen.unwrap_or(0))
}

fn count_unseen(
    conn: &Connection,
    profile_id: &str,
    seen_through_seq: i64,
) -> Result<u32, StorageError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM app_events
         WHERE profile_id = ?1 AND type = 'achievement_unlocked' AND seq > ?2",
        params![profile_id, seen_through_seq],
        |row| row.get(0),
    )?;
    u32::try_from(count).map_err(|_| activity_label(ACTIVITY_PAYLOAD_LABEL))
}

impl Database {
    pub fn has_activity_achievements_schema(&self) -> Result<bool, StorageError> {
        has_activity_achievements_schema(&self.conn)
    }

    /// Records one bounded owner interaction as a profile app event. The
    /// payload must be unchanged by the redactor; a canary-shaped token fails
    /// closed before any write.
    pub fn record_owner_interaction(
        &mut self,
        profile_id: &str,
        interaction: OwnerInteraction,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<AppEventRecord, StorageError> {
        require_activity_achievements_schema(&self.conn)?;
        validate_activity_identity(profile_id)?;
        let payload = interaction.to_payload().map_err(activity_error)?;
        redact_unchanged(profile_id, &payload, redactor)?;
        let now = clock.now_unix_seconds();
        if now < 0 {
            return Err(activity_label(ACTIVITY_PAYLOAD_LABEL));
        }
        append_app_event(
            &mut self.conn,
            profile_id,
            EventType::OwnerInteractionRecorded,
            payload,
            now,
        )
    }

    /// Records that a restart recovery resumed one task from retained state.
    pub fn record_restart_recovery(
        &mut self,
        profile_id: &str,
        project_id: &str,
        task_id: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<AppEventRecord, StorageError> {
        require_activity_achievements_schema(&self.conn)?;
        validate_activity_identity(profile_id)?;
        validate_activity_identity(project_id)?;
        validate_activity_identity(task_id)?;
        let payload = RestartRecoveryRecord {
            project_id: project_id.to_string(),
            task_id: task_id.to_string(),
        }
        .to_payload()
        .map_err(activity_error)?;
        redact_unchanged(profile_id, &payload, redactor)?;
        let now = clock.now_unix_seconds();
        if now < 0 {
            return Err(activity_label(ACTIVITY_PAYLOAD_LABEL));
        }
        append_app_event(
            &mut self.conn,
            profile_id,
            EventType::RestartRecoveryRecorded,
            payload,
            now,
        )
    }

    /// Evaluates all 17 catalogue goals over recorded facts and persists newly
    /// unlocked goals plus one `achievement_unlocked` app event each in one
    /// immediate transaction. Existing unlocks keep their timestamp.
    pub fn evaluate_achievements(
        &mut self,
        profile_id: &str,
        clock: &dyn Clock,
    ) -> Result<AchievementPage, StorageError> {
        require_activity_achievements_schema(&self.conn)?;
        validate_activity_identity(profile_id)?;
        let facts = load_achievement_facts(&self.conn, profile_id)?;
        let evaluations = evaluate_achievement_facts(profile_id, &facts).map_err(activity_error)?;
        let existing: BTreeSet<String> = load_persisted_unlocks(&self.conn, profile_id)?
            .into_iter()
            .map(|unlock| unlock.goal_id)
            .collect();
        let newly_unlocked: Vec<&'static str> = ACHIEVEMENT_GOALS
            .iter()
            .filter(|goal| {
                !existing.contains(goal.id)
                    && evaluations
                        .iter()
                        .any(|evaluation| evaluation.goal_id == goal.id && evaluation.unlocked)
            })
            .map(|goal| goal.id)
            .collect();
        if !newly_unlocked.is_empty() {
            let now = clock.now_unix_seconds();
            if now < 0 {
                return Err(activity_label(ACTIVITY_PAYLOAD_LABEL));
            }
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            for goal_id in newly_unlocked {
                let already: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM achievement_unlocks WHERE profile_id = ?1 AND goal_id = ?2",
                        params![profile_id, goal_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                if already.is_some() {
                    continue;
                }
                tx.execute(
                    "INSERT INTO achievement_unlocks (profile_id, goal_id, unlocked_at)
                     VALUES (?1, ?2, ?3)",
                    params![profile_id, goal_id, now],
                )?;
                let payload = AchievementUnlockRecord {
                    goal_id,
                    unlocked_at: now,
                }
                .to_payload();
                let payload_json = serde_json::to_string(&payload)?;
                tx.execute(
                    "INSERT INTO app_events
                        (profile_id, type, payload_json, created_at, schema_version)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        profile_id,
                        EventType::AchievementUnlocked.as_str(),
                        payload_json,
                        now,
                        i64::from(EVENT_SCHEMA_VERSION)
                    ],
                )?;
            }
            tx.commit()?;
        }
        self.achievement_page(profile_id)
    }

    /// Read-only achievement page: masked hidden goals, bounded visible
    /// progress, persisted timestamps and unseen unlock notices.
    pub fn achievement_page(&self, profile_id: &str) -> Result<AchievementPage, StorageError> {
        require_activity_achievements_schema(&self.conn)?;
        validate_activity_identity(profile_id)?;
        let facts = load_achievement_facts(&self.conn, profile_id)?;
        let evaluations = evaluate_achievement_facts(profile_id, &facts).map_err(activity_error)?;
        let unlocks = load_persisted_unlocks(&self.conn, profile_id)?;
        let mut unlock_events: Vec<(i64, &'static str, i64)> = Vec::new();
        for app in &facts.app_events {
            if app.event_type == EventType::AchievementUnlocked {
                let unlock =
                    AchievementUnlockRecord::from_payload(&app.payload).map_err(activity_error)?;
                unlock_events.push((app.seq, unlock.goal_id, unlock.unlocked_at));
            }
        }
        let seen_through_seq = load_seen_through_seq(&self.conn, profile_id)?;
        assemble_achievement_page(
            profile_id,
            &evaluations,
            &unlocks,
            &unlock_events,
            seen_through_seq,
        )
        .map_err(activity_error)
    }

    /// Advances the per-profile unseen-notice mark. The mark may not move
    /// backwards and may not pass the profile's latest app event sequence.
    pub fn mark_achievement_notices_seen(
        &mut self,
        profile_id: &str,
        up_to_seq: i64,
        clock: &dyn Clock,
    ) -> Result<AchievementNoticeState, StorageError> {
        require_activity_achievements_schema(&self.conn)?;
        validate_activity_identity(profile_id)?;
        if up_to_seq < 0 {
            return Err(activity_label(ACTIVITY_NOTICE_SCOPE_LABEL));
        }
        let now = clock.now_unix_seconds();
        if now < 0 {
            return Err(activity_label(ACTIVITY_PAYLOAD_LABEL));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let max_seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM app_events WHERE profile_id = ?1",
            params![profile_id],
            |row| row.get(0),
        )?;
        if up_to_seq > max_seq {
            return Err(activity_label(ACTIVITY_NOTICE_SCOPE_LABEL));
        }
        let current: Option<i64> = tx
            .query_row(
                "SELECT seen_through_seq FROM achievement_notice_state WHERE profile_id = ?1",
                params![profile_id],
                |row| row.get(0),
            )
            .optional()?;
        if current.is_some_and(|current| up_to_seq < current) {
            return Err(activity_label(ACTIVITY_NOTICE_STATE_LABEL));
        }
        tx.execute(
            "INSERT INTO achievement_notice_state (profile_id, seen_through_seq, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(profile_id) DO UPDATE SET
                 seen_through_seq = excluded.seen_through_seq,
                 updated_at = excluded.updated_at",
            params![profile_id, up_to_seq, now],
        )?;
        let unseen_count = count_unseen(&tx, profile_id, up_to_seq)?;
        tx.commit()?;
        Ok(AchievementNoticeState {
            profile_id: profile_id.to_string(),
            seen_through_seq: up_to_seq,
            unseen_count,
        })
    }

    /// Deterministic bounded page of recorded profile app events.
    pub fn list_app_events(
        &self,
        profile_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<AppEventRecord>, StorageError> {
        require_activity_achievements_schema(&self.conn)?;
        validate_activity_identity(profile_id)?;
        if after_seq < 0 || limit == 0 || limit > MAX_APP_EVENT_PAGE {
            return Err(activity_label(ACTIVITY_PAYLOAD_LABEL));
        }
        let mut stmt = self.conn.prepare(
            "SELECT seq, profile_id, type, payload_json, created_at, schema_version
             FROM app_events WHERE profile_id = ?1 AND seq > ?2 ORDER BY seq ASC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![profile_id, after_seq, i64::from(limit)], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
            ))
        })?;
        let mut events = Vec::new();
        for row in rows {
            events.push(decode_app_event_row(row?)?);
        }
        Ok(events)
    }

    /// Read-only deterministic office projection for one project. No schema-31
    /// gate: it reads only foundation and WP05 tables in one read snapshot.
    pub fn activity_office_projection(
        &self,
        project_id: &str,
    ) -> Result<OfficeProjection, StorageError> {
        validate_activity_identity(project_id)?;
        let tx = self.conn.unchecked_transaction()?;
        let mut tasks: Vec<OfficeTaskFact> = {
            let mut stmt = tx.prepare(
                "SELECT task_id, status FROM tasks WHERE project_id = ?1 ORDER BY task_id ASC",
            )?;
            let rows = stmt.query_map(params![project_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut tasks = Vec::new();
            for row in rows {
                let (task_id, status_label) = row?;
                let status = TaskStatus::from_str(&status_label)
                    .map_err(|_| activity_label(ACTIVITY_PROJECTION_LABEL))?;
                tasks.push(OfficeTaskFact { task_id, status });
            }
            tasks
        };
        tasks.sort_by(|left, right| left.task_id.cmp(&right.task_id));

        let events: Vec<EventEnvelope> = {
            let mut stmt = tx.prepare(
                "SELECT seq, project_id, task_id, type, payload_json, state_version, created_at, schema_version
                 FROM events WHERE project_id = ?1 ORDER BY seq ASC",
            )?;
            let rows = stmt.query_map(params![project_id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, i64>(7)?,
                ))
            })?;
            let mut events = Vec::new();
            for row in rows {
                events.push(decode_project_event_row(row?, ACTIVITY_PROJECTION_LABEL)?);
            }
            events
        };

        let has_delegations = table_exists(&tx, "task_delegations")?;
        let has_receipts = table_exists(&tx, "delegation_receipts")?;
        let slots: Vec<OfficeSlotFact> = if has_delegations {
            let receipt_count_sql = if has_receipts {
                "(SELECT COUNT(*) FROM delegation_receipts r
                  WHERE r.project_id = d.project_id AND r.task_id = d.task_id AND r.slot = d.slot)"
            } else {
                "0"
            };
            let mut stmt = tx.prepare(&format!(
                "SELECT d.task_id, d.slot, d.state, d.started_at, d.finished_at, {receipt_count_sql}
                 FROM task_delegations d WHERE d.project_id = ?1
                 ORDER BY d.started_at ASC, d.task_id ASC, d.slot ASC"
            ))?;
            let rows = stmt.query_map(params![project_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            })?;
            let mut slots = Vec::new();
            for row in rows {
                let (task_id, slot, state, started_at, finished_at, receipts) = row?;
                let state = OfficeSlotState::from_label(&state).map_err(activity_error)?;
                let receipts = u32::try_from(receipts)
                    .map_err(|_| activity_label(ACTIVITY_PROJECTION_LABEL))?;
                slots.push(OfficeSlotFact {
                    task_id,
                    slot,
                    state,
                    started_at,
                    finished_at,
                    receipts,
                });
            }
            slots
        } else {
            Vec::new()
        };

        let projection = project_office(&OfficeProjectionInput {
            project_id: project_id.to_string(),
            events,
            tasks,
            slots,
        })
        .map_err(activity_error)?;
        tx.commit()?;
        Ok(projection)
    }
}
