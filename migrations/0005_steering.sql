-- WP05 slice 2: versioned steering records that invalidate only affected
-- steps and approvals while preserving unaffected evidence.
-- Applied exactly once inside a transaction by synapbench-storage.

ALTER TABLE tasks ADD COLUMN steering_version INTEGER NOT NULL DEFAULT 0;

CREATE TABLE task_steering (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    from_step INTEGER NOT NULL,
    invalidated_steps_json TEXT NOT NULL,
    invalidated_approvals_json TEXT NOT NULL,
    note TEXT,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (task_id, version),
    CHECK (version >= 1),
    CHECK (from_step >= 0)
);

CREATE INDEX task_steering_task_idx
    ON task_steering (project_id, task_id, version);
