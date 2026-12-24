-- WP10 configurable per-project telemetry retention policy (telemetry contract 3,
-- ADR 0137). Forward-only; creates one STRICT table holding at most one
-- max-event-age bound per project. Upgrading a schema-34 database preserves
-- every existing row and backfills nothing.

CREATE TABLE telemetry_retention_policies (
    project_id TEXT PRIMARY KEY,
    max_event_age_seconds INTEGER NOT NULL CHECK (max_event_age_seconds BETWEEN 1 AND 315360000),
    policy_version INTEGER NOT NULL CHECK (policy_version >= 1),
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
    schema_version INTEGER NOT NULL CHECK (schema_version = 1)
) STRICT;
