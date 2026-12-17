-- Durable trigger definitions with explicit activation and append-only firing
-- history for scheduling; rows are never deleted and no rows are backfilled.
CREATE TABLE trigger_definitions (
    project_id TEXT NOT NULL,
    trigger_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('one_time', 'interval', 'recurring')),
    timezone TEXT NOT NULL,
    local_date TEXT,
    local_time TEXT,
    interval_seconds INTEGER,
    anchor_at INTEGER,
    window_start INTEGER,
    window_end INTEGER,
    missed_policy TEXT NOT NULL CHECK (missed_policy IN ('skip', 'coalesce_one')),
    template TEXT NOT NULL,
    budget_tokens INTEGER,
    tokens_per_firing INTEGER,
    deadline_seconds INTEGER,
    state TEXT NOT NULL CHECK (state IN ('disabled', 'enabled', 'cancelled')),
    last_slot INTEGER,
    version INTEGER NOT NULL CHECK (version >= 1),
    actor TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    effective_from INTEGER NOT NULL,
    PRIMARY KEY (project_id, trigger_id)
) STRICT;

CREATE TABLE trigger_firings (
    project_id TEXT NOT NULL,
    trigger_id TEXT NOT NULL,
    scheduled_slot INTEGER NOT NULL,
    outcome TEXT NOT NULL CHECK (outcome IN (
        'fired', 'fired_coalesced', 'skipped_missed', 'skipped_outside_window',
        'skipped_deadline_passed', 'skipped_nonexistent_time', 'refused_budget'
    )),
    task_id TEXT,
    debit_tokens INTEGER NOT NULL DEFAULT 0 CHECK (debit_tokens >= 0),
    recorded_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, trigger_id, scheduled_slot),
    FOREIGN KEY (project_id, trigger_id)
        REFERENCES trigger_definitions (project_id, trigger_id)
) STRICT;

CREATE INDEX trigger_firings_trigger_idx
    ON trigger_firings (project_id, trigger_id, scheduled_slot);
