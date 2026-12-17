-- Durable host-recorded step outcomes, bounded loop-stop evidence and explicit
-- strategy-change records for loop detection; rows are never deleted.
CREATE TABLE step_outcomes (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    seq INTEGER NOT NULL CHECK (seq >= 1),
    kind TEXT NOT NULL CHECK (kind IN (
        'failure', 'tool_call', 'rewrite', 'read',
        'delegation', 'narration', 'compression', 'spend'
    )),
    fingerprint TEXT NOT NULL,
    step INTEGER NOT NULL CHECK (step >= 0),
    recorded_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, seq)
) STRICT;

CREATE INDEX step_outcomes_attempt_idx
    ON step_outcomes (project_id, task_id, attempt, seq);

CREATE TABLE loop_stops (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    ordinal INTEGER NOT NULL CHECK (ordinal >= 1),
    trigger TEXT NOT NULL CHECK (trigger IN (
        'repeated_failure', 'oscillation', 'repeated_outcome'
    )),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, ordinal)
) STRICT;

CREATE TABLE loop_evidence (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK (ordinal >= 1),
    position INTEGER NOT NULL CHECK (position BETWEEN 0 AND 7),
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    kind TEXT NOT NULL CHECK (kind IN (
        'failure', 'tool_call', 'rewrite', 'read',
        'delegation', 'narration', 'compression', 'spend'
    )),
    fingerprint TEXT NOT NULL,
    occurrences INTEGER NOT NULL CHECK (occurrences >= 2),
    first_seq INTEGER NOT NULL CHECK (first_seq >= 1),
    last_seq INTEGER NOT NULL CHECK (last_seq >= first_seq),
    first_step INTEGER NOT NULL CHECK (first_step >= 0),
    last_step INTEGER NOT NULL CHECK (last_step >= 0),
    PRIMARY KEY (project_id, task_id, ordinal, position),
    FOREIGN KEY (project_id, task_id, ordinal)
        REFERENCES loop_stops (project_id, task_id, ordinal)
) STRICT;

CREATE TABLE loop_strategy_changes (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    version INTEGER NOT NULL CHECK (version >= 1),
    strategy TEXT NOT NULL,
    note TEXT NOT NULL,
    recorded_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, attempt, version)
) STRICT;
