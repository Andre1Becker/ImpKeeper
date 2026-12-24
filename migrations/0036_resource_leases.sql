-- WP05 named-resource fenced leases (orchestrator contract 39, ADR 0149).
-- Forward-only; creates the STRICT append-only named-resource lease ledger.
-- Existing rows are preserved and nothing is backfilled.

CREATE TABLE resource_leases (
    project_id TEXT NOT NULL CHECK (length(project_id) BETWEEN 1 AND 64),
    resource_kind TEXT NOT NULL CHECK (
        resource_kind IN ('device', 'host', 'browser_profile', 'account', 'external_api_target')
    ),
    resource_name TEXT NOT NULL CHECK (length(resource_name) BETWEEN 1 AND 128),
    lease_epoch INTEGER NOT NULL CHECK (lease_epoch >= 1),
    task_id TEXT NOT NULL CHECK (length(task_id) BETWEEN 1 AND 64),
    task_lease_epoch INTEGER NOT NULL CHECK (task_lease_epoch >= 1),
    mode TEXT NOT NULL CHECK (mode IN ('exclusive', 'shared')),
    state TEXT NOT NULL CHECK (state IN ('active', 'released', 'expired')),
    acquired_at INTEGER NOT NULL,
    heartbeat_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    ended_at INTEGER,
    PRIMARY KEY (project_id, resource_kind, resource_name, lease_epoch),
    CHECK (heartbeat_at >= acquired_at),
    CHECK (expires_at >= acquired_at),
    CHECK (
        (state = 'active' AND ended_at IS NULL)
        OR (state IN ('released', 'expired') AND ended_at IS NOT NULL)
    )
) STRICT;

CREATE INDEX resource_leases_resource_state_idx
    ON resource_leases (project_id, resource_kind, resource_name, state);
CREATE INDEX resource_leases_task_state_idx
    ON resource_leases (project_id, task_id, state);
CREATE UNIQUE INDEX resource_leases_one_exclusive_active
    ON resource_leases (project_id, resource_kind, resource_name)
    WHERE state = 'active' AND mode = 'exclusive';
CREATE UNIQUE INDEX resource_leases_task_active
    ON resource_leases (project_id, resource_kind, resource_name, task_id)
    WHERE state = 'active';
