-- WP01 foundation schema: versioned tasks, append-only redacted events,
-- checkpoints, effect journal, retention floor and FTS5 search.
-- Applied exactly once inside a transaction by synapbench-storage.

CREATE TABLE metadata (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE tasks (
    task_id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    status TEXT NOT NULL,
    step INTEGER NOT NULL DEFAULT 0,
    version INTEGER NOT NULL DEFAULT 1,
    wait_reason TEXT,
    updated_at INTEGER NOT NULL,
    CHECK (version >= 1)
);

CREATE INDEX tasks_project_idx ON tasks (project_id);

CREATE TABLE events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    type TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    state_version INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    schema_version INTEGER NOT NULL
);

CREATE INDEX events_project_task_seq_idx
    ON events (project_id, task_id, seq);

CREATE TABLE checkpoints (
    task_id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    step INTEGER NOT NULL,
    state_json TEXT NOT NULL,
    event_seq INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE journal (
    idem_key TEXT PRIMARY KEY,
    task_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    effect_id TEXT NOT NULL,
    state TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    receipt_json TEXT,
    updated_at INTEGER NOT NULL,
    CHECK (state IN (
        'prepared', 'dispatched', 'confirmed', 'rejected',
        'uncertain', 'reconciled', 'compensated'
    ))
);

CREATE UNIQUE INDEX journal_project_task_effect_idx
    ON journal (project_id, task_id, effect_id);

CREATE TABLE retention_floor (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    min_seq INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id)
);

CREATE VIRTUAL TABLE events_fts USING fts5 (
    project_id UNINDEXED,
    task_id UNINDEXED,
    event_type,
    text
);
