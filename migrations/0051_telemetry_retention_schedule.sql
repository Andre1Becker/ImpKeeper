-- WP10 opt-in non-event retention schedule (telemetry contract 9, ADR 0206).
-- Forward-only; creates one STRICT table holding at most one schedule record
-- per project task. No row means the schedule is disabled. Upgrading a
-- schema-50 database preserves every existing row and backfills nothing.

CREATE TABLE telemetry_retention_schedules (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    max_age_seconds INTEGER NOT NULL CHECK (max_age_seconds BETWEEN 1 AND 315360000),
    interval_seconds INTEGER NOT NULL CHECK (interval_seconds BETWEEN 1 AND 315360000),
    next_due_at INTEGER NOT NULL CHECK (next_due_at >= 0),
    last_tick_at INTEGER CHECK (last_tick_at IS NULL OR last_tick_at >= 0),
    tick_count INTEGER NOT NULL CHECK (tick_count >= 0),
    schedule_version INTEGER NOT NULL CHECK (schedule_version >= 1),
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
    schema_version INTEGER NOT NULL CHECK (schema_version = 1),
    PRIMARY KEY (project_id, task_id),
    CHECK ((last_tick_at IS NULL) = (tick_count = 0)),
    CHECK (last_tick_at IS NULL OR last_tick_at <= updated_at),
    CHECK (next_due_at = updated_at + interval_seconds)
) STRICT;
