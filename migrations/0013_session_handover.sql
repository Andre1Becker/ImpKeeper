-- Versioned session rotation and provider-change handover: append-only
-- handover records, provider-neutral canonical context snapshots and a
-- handover attempt mode. Rows are never deleted and no rows are backfilled.
-- task_attempts is rebuilt to extend its mode check; dependent
-- task_delegations rows are preserved and the migration runner disables
-- foreign-key enforcement around migrations while re-validating afterwards.

CREATE TABLE task_context_snapshots (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    entries_json TEXT NOT NULL,
    loss_notes_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, version)
) STRICT;

CREATE TABLE task_handovers (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    handover_seq INTEGER NOT NULL CHECK (handover_seq >= 1),
    kind TEXT NOT NULL CHECK (kind IN ('session_rotation', 'provider_change', 'failover')),
    source_provider TEXT NOT NULL,
    source_model TEXT NOT NULL,
    target_provider TEXT NOT NULL,
    target_model TEXT NOT NULL,
    source_session TEXT NOT NULL,
    target_session TEXT NOT NULL,
    note TEXT NOT NULL,
    checkpoint_version INTEGER NOT NULL CHECK (checkpoint_version >= 1),
    context_version INTEGER NOT NULL CHECK (context_version >= 1),
    actor TEXT NOT NULL,
    recorded_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, handover_seq)
) STRICT;

CREATE TABLE task_attempts_new (
    attempt_id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    attempt_number INTEGER NOT NULL,
    mode TEXT NOT NULL CHECK (mode IN ('initial', 'retry', 'restart', 'handover')),
    settings_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    ended_at INTEGER,
    handover_seq INTEGER,
    UNIQUE (task_id, attempt_number),
    CHECK (attempt_number >= 1),
    CHECK (handover_seq IS NULL OR (mode = 'handover' AND handover_seq >= 1)),
    CHECK (mode <> 'handover' OR handover_seq IS NOT NULL)
);

INSERT INTO task_attempts_new
    (attempt_id, project_id, task_id, attempt_number, mode,
     settings_json, created_at, ended_at, handover_seq)
SELECT attempt_id, project_id, task_id, attempt_number, mode,
       settings_json, created_at, ended_at, NULL
FROM task_attempts;

DROP TABLE task_attempts;
ALTER TABLE task_attempts_new RENAME TO task_attempts;

CREATE INDEX task_attempts_task_idx
    ON task_attempts (project_id, task_id, attempt_number);
