-- WP05 orchestrator schema: durable leases, attempt history, versioned
-- checkpoint history and lifecycle columns on the shared tasks table.
-- Applied exactly once inside a transaction by synapbench-storage.

ALTER TABLE tasks ADD COLUMN resume_policy TEXT NOT NULL DEFAULT 'auto';
ALTER TABLE tasks ADD COLUMN next_eligible_at INTEGER;
ALTER TABLE tasks ADD COLUMN attempt INTEGER NOT NULL DEFAULT 1;
ALTER TABLE tasks ADD COLUMN lease_epoch INTEGER NOT NULL DEFAULT 0;

CREATE TABLE task_leases (
    task_id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    owner TEXT NOT NULL,
    lease_epoch INTEGER NOT NULL,
    acquired_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    heartbeat_at INTEGER NOT NULL,
    CHECK (lease_epoch >= 1),
    CHECK (expires_at >= acquired_at)
);

CREATE INDEX task_leases_expiry_idx ON task_leases (expires_at);

CREATE TABLE task_attempts (
    attempt_id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    attempt_number INTEGER NOT NULL,
    mode TEXT NOT NULL CHECK (mode IN ('initial', 'retry', 'restart')),
    settings_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    ended_at INTEGER,
    UNIQUE (task_id, attempt_number),
    CHECK (attempt_number >= 1)
);

CREATE INDEX task_attempts_task_idx
    ON task_attempts (project_id, task_id, attempt_number);

CREATE TABLE checkpoint_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    step INTEGER NOT NULL,
    state_json TEXT NOT NULL,
    event_seq INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (task_id, version),
    CHECK (version >= 1)
);

CREATE INDEX checkpoint_history_task_idx
    ON checkpoint_history (project_id, task_id, version);

-- Backfill an initial attempt row for tasks created before schema version 4
-- so upgraded databases remain claimable and retryable; terminal legacy tasks
-- get a closed attempt.
INSERT INTO task_attempts
    (attempt_id, project_id, task_id, attempt_number, mode, settings_json,
     created_at, ended_at)
SELECT task_id || '-a' || attempt, project_id, task_id, attempt, 'initial', '{}',
       updated_at,
       CASE WHEN status IN ('completed', 'failed', 'cancelled') THEN updated_at ELSE NULL END
FROM tasks
WHERE NOT EXISTS (
    SELECT 1 FROM task_attempts a
    WHERE a.task_id = tasks.task_id AND a.attempt_number = tasks.attempt
);
