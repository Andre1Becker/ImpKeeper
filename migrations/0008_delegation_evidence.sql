-- Verified evidence and explicit, historical checkpoint links. No backfill:
-- the legacy verified outcome alone is not evidence.
CREATE UNIQUE INDEX task_delegations_scope_idx
    ON task_delegations (project_id, task_id, slot);
CREATE UNIQUE INDEX checkpoint_history_scope_idx
    ON checkpoint_history (project_id, task_id, version);

CREATE TABLE delegation_receipts (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    slot TEXT NOT NULL,
    criterion_index INTEGER NOT NULL CHECK (criterion_index BETWEEN 0 AND 15),
    evidence_id INTEGER NOT NULL CHECK (evidence_id BETWEEN 1 AND 4294967295),
    PRIMARY KEY (project_id, task_id, slot, criterion_index),
    FOREIGN KEY (project_id, task_id, slot)
        REFERENCES task_delegations (project_id, task_id, slot)
) STRICT;

CREATE TABLE checkpoint_delegation_links (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    checkpoint_version INTEGER NOT NULL,
    slot TEXT NOT NULL,
    PRIMARY KEY (project_id, task_id, checkpoint_version, slot),
    FOREIGN KEY (project_id, task_id, checkpoint_version)
        REFERENCES checkpoint_history (project_id, task_id, version),
    FOREIGN KEY (project_id, task_id, slot)
        REFERENCES task_delegations (project_id, task_id, slot)
) STRICT;
