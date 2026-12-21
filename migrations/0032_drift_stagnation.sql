-- Checkpoint drift and stagnation detection: append-only versioned goal
-- contracts, the attempt that saved each checkpoint version, host-recorded
-- progress reports bound to a checkpoint version, bounded drift findings and
-- stagnation stop records. Rows are never deleted and nothing is backfilled.
CREATE TABLE task_goal_contracts (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    goal_version INTEGER NOT NULL CHECK (goal_version >= 1),
    criteria_json TEXT NOT NULL,
    non_goals_json TEXT NOT NULL,
    write_scope_json TEXT NOT NULL,
    token_budget INTEGER CHECK (token_budget IS NULL OR token_budget > 0),
    cost_budget_micros INTEGER CHECK (cost_budget_micros IS NULL OR cost_budget_micros > 0),
    deadline_at INTEGER CHECK (deadline_at IS NULL OR deadline_at > 0),
    stagnation_window INTEGER NOT NULL CHECK (stagnation_window BETWEEN 2 AND 16),
    recorded_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, goal_version)
) STRICT;

CREATE TABLE checkpoint_attempts (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    checkpoint_version INTEGER NOT NULL CHECK (checkpoint_version >= 1),
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    PRIMARY KEY (project_id, task_id, checkpoint_version)
) STRICT;

CREATE TABLE progress_reports (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    seq INTEGER NOT NULL CHECK (seq >= 1),
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    goal_version INTEGER NOT NULL CHECK (goal_version >= 1),
    checkpoint_version INTEGER NOT NULL CHECK (checkpoint_version >= 1),
    touched_paths_json TEXT NOT NULL,
    step_tags_json TEXT NOT NULL,
    tokens_spent INTEGER NOT NULL CHECK (tokens_spent >= 0),
    cost_spent_micros INTEGER NOT NULL CHECK (cost_spent_micros >= 0),
    criteria_json TEXT NOT NULL,
    evidence_json TEXT NOT NULL,
    artifacts_json TEXT NOT NULL,
    made_progress INTEGER NOT NULL CHECK (made_progress IN (0, 1)),
    spending INTEGER NOT NULL CHECK (spending IN (0, 1)),
    finding_count INTEGER NOT NULL CHECK (finding_count >= 0),
    outcome TEXT NOT NULL CHECK (outcome IN (
        'none', 'drift_detected', 'stagnation_detected', 'stagnation_escalated'
    )),
    recorded_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, seq),
    UNIQUE (project_id, task_id, checkpoint_version),
    FOREIGN KEY (project_id, task_id, goal_version)
        REFERENCES task_goal_contracts (project_id, task_id, goal_version)
) STRICT;

CREATE INDEX progress_reports_attempt_idx
    ON progress_reports (project_id, task_id, attempt, seq);

CREATE TABLE drift_findings (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    seq INTEGER NOT NULL CHECK (seq >= 1),
    position INTEGER NOT NULL CHECK (position BETWEEN 0 AND 7),
    kind TEXT NOT NULL CHECK (kind IN (
        'write_scope', 'non_goal', 'token_budget', 'cost_budget', 'deadline'
    )),
    subject TEXT,
    observed INTEGER,
    limit_value INTEGER,
    PRIMARY KEY (project_id, task_id, seq, position),
    FOREIGN KEY (project_id, task_id, seq)
        REFERENCES progress_reports (project_id, task_id, seq)
) STRICT;

CREATE TABLE stagnation_stops (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK (ordinal >= 1),
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    goal_version INTEGER NOT NULL CHECK (goal_version >= 1),
    report_seq INTEGER NOT NULL CHECK (report_seq >= 1),
    window_size INTEGER NOT NULL CHECK (window_size BETWEEN 2 AND 16),
    outcome TEXT NOT NULL CHECK (outcome IN ('stagnation_detected', 'stagnation_escalated')),
    strategy_version_at_stop INTEGER NOT NULL CHECK (strategy_version_at_stop >= 0),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, ordinal),
    FOREIGN KEY (project_id, task_id, report_seq)
        REFERENCES progress_reports (project_id, task_id, seq)
) STRICT;
