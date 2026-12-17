-- Durable competing-write candidates, open conflict groups and explicit
-- promotion/discard state; losing candidates and prior rows are never deleted.
CREATE TABLE write_candidates (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    candidate TEXT NOT NULL,
    write_target TEXT NOT NULL,
    base_revision TEXT NOT NULL,
    writer_id TEXT NOT NULL,
    intended_scope TEXT NOT NULL,
    artifact_reference TEXT NOT NULL,
    integrity TEXT NOT NULL,
    evidence_id INTEGER NOT NULL CHECK (evidence_id BETWEEN 1 AND 4294967295),
    verified INTEGER NOT NULL CHECK (verified = 1),
    merge_ready INTEGER NOT NULL CHECK (merge_ready = 1),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, candidate)
) STRICT;

CREATE INDEX write_candidates_group_idx
    ON write_candidates
       (project_id, task_id, attempt, write_target, base_revision, created_at, candidate);

CREATE TABLE write_conflicts (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    write_target TEXT NOT NULL,
    base_revision TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('open', 'resolved', 'discarded')),
    created_at INTEGER NOT NULL,
    resolved_at INTEGER,
    resolved_by TEXT,
    promoted_candidate TEXT,
    PRIMARY KEY (project_id, task_id, attempt, write_target, base_revision),
    CHECK (
        (state = 'open' AND resolved_at IS NULL AND resolved_by IS NULL
            AND promoted_candidate IS NULL)
        OR (state = 'resolved' AND resolved_at IS NOT NULL AND resolved_by IS NOT NULL
            AND promoted_candidate IS NOT NULL)
        OR (state = 'discarded' AND resolved_at IS NOT NULL AND resolved_by IS NOT NULL
            AND promoted_candidate IS NULL)
    )
) STRICT;

CREATE INDEX write_conflicts_task_state_idx
    ON write_conflicts (project_id, task_id, state);
