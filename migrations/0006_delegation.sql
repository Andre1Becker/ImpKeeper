-- Root delegation ledger. Slot identity is stable across attempts and leases.
CREATE TABLE task_delegations (
    task_id TEXT NOT NULL,
    slot TEXT NOT NULL,
    project_id TEXT NOT NULL,
    attempt INTEGER NOT NULL,
    task_version INTEGER NOT NULL,
    lease_epoch INTEGER NOT NULL,
    lease_owner TEXT NOT NULL,
    required INTEGER NOT NULL CHECK (required IN (0, 1)),
    state TEXT NOT NULL CHECK (state IN ('started', 'verified', 'required_failed', 'optional_failed')),
    started_at INTEGER NOT NULL,
    finished_at INTEGER,
    PRIMARY KEY (task_id, slot),
    FOREIGN KEY (task_id, attempt) REFERENCES task_attempts (task_id, attempt_number),
    CHECK ((state = 'started') = (finished_at IS NULL)),
    CHECK (state <> 'required_failed' OR required = 1),
    CHECK (state <> 'optional_failed' OR required = 0)
);
