-- Source-labelled ETA bounds, derived values and per-attempt agent hints.
-- Bounds configure either an absolute deadline or an active-work time budget
-- per task or open delegation slot; derived values are append-only snapshots
-- keyed by durable scope; the latest structured agent hint is kept per attempt
-- so a later attempt never inherits an earlier attempt's reference. Bounds and
-- derived rows are never deleted and no rows are backfilled.

CREATE TABLE eta_bounds (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    scope TEXT NOT NULL CHECK (scope IN ('task', 'slot')),
    slot TEXT NOT NULL DEFAULT '',
    deadline_at INTEGER,
    time_budget_seconds INTEGER,
    active_seconds INTEGER NOT NULL DEFAULT 0 CHECK (active_seconds >= 0),
    last_accounted_at INTEGER,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, scope, slot),
    CHECK ((scope = 'task' AND slot = '') OR (scope = 'slot' AND slot <> '')),
    CHECK ((deadline_at IS NULL) <> (time_budget_seconds IS NULL)),
    CHECK (time_budget_seconds IS NULL
           OR (time_budget_seconds >= 1 AND time_budget_seconds <= 31622400))
) STRICT;

CREATE TABLE eta_values (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    scope TEXT NOT NULL CHECK (scope IN ('task', 'attempt', 'slot')),
    scope_ref TEXT NOT NULL,
    seq INTEGER NOT NULL CHECK (seq >= 1),
    source TEXT NOT NULL CHECK (source IN ('deadline', 'historical', 'agent estimate', 'unknown')),
    computed_at INTEGER NOT NULL,
    estimated_at INTEGER,
    remaining_seconds INTEGER,
    earliest_at INTEGER,
    latest_at INTEGER,
    agent_estimate_seconds INTEGER,
    agent_model TEXT,
    agent_attempt INTEGER,
    sample_size INTEGER,
    PRIMARY KEY (project_id, task_id, scope, scope_ref, seq)
) STRICT;

CREATE TABLE eta_agent_hints (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    remaining_seconds INTEGER NOT NULL
        CHECK (remaining_seconds >= 1 AND remaining_seconds <= 2592000),
    model TEXT NOT NULL,
    recorded_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, attempt)
) STRICT;
