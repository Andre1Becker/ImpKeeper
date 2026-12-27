-- WP05 agent arbitration (Round 22 Q277): conflicting non-write agent results
-- and their explicit selection. Forward-only; backfills nothing. Candidates
-- are never deleted.
CREATE TABLE result_candidates (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    subject TEXT NOT NULL,
    candidate TEXT NOT NULL,
    producer_id TEXT NOT NULL,
    result_digest TEXT NOT NULL,
    artifact_reference TEXT NOT NULL,
    evidence_id INTEGER NOT NULL CHECK (evidence_id BETWEEN 1 AND 4294967295),
    evidence_class TEXT NOT NULL CHECK (evidence_class IN ('claim', 'source', 'check')),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, candidate)
) STRICT;

CREATE INDEX result_candidates_group_idx
    ON result_candidates (project_id, task_id, attempt, subject, candidate);

CREATE TABLE result_conflicts (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    subject TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('open', 'resolved')),
    created_at INTEGER NOT NULL,
    resolved_at INTEGER,
    method TEXT CHECK (method IN ('evidence', 'review', 'owner')),
    resolved_by TEXT,
    selected_candidate TEXT,
    review_evidence_id INTEGER,
    -- A candidate differing from the stored set was refused at the limit; only
    -- the owner may decide such a conflict.
    overflowed INTEGER NOT NULL DEFAULT 0 CHECK (overflowed IN (0, 1)),
    PRIMARY KEY (project_id, task_id, attempt, subject),
    CHECK (
        (state = 'open' AND resolved_at IS NULL AND method IS NULL AND resolved_by IS NULL
            AND selected_candidate IS NULL AND review_evidence_id IS NULL)
        OR (state = 'resolved' AND resolved_at IS NOT NULL AND method IS NOT NULL
            AND resolved_by IS NOT NULL AND selected_candidate IS NOT NULL
            AND (method = 'review') = (review_evidence_id IS NOT NULL))
    )
) STRICT;

CREATE INDEX result_conflicts_task_state_idx
    ON result_conflicts (project_id, task_id, state);
