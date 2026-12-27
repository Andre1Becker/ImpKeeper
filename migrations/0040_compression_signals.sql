-- WP07 compression-compatibility signals (Round 26 Q312/Q313): typed reports
-- that a model could not use a compressed result. Forward-only; backfills
-- nothing. Rows are never deleted; an owner clear stamps the record.
CREATE TABLE context_compression_signals (
    project_id TEXT NOT NULL,
    signal_seq INTEGER NOT NULL CHECK (signal_seq >= 1),
    task_id TEXT NOT NULL,
    model TEXT NOT NULL,
    action TEXT NOT NULL,
    actor TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    cleared_at INTEGER,
    cleared_by TEXT,
    PRIMARY KEY (project_id, signal_seq),
    CHECK ((cleared_at IS NULL) = (cleared_by IS NULL))
) STRICT;

CREATE UNIQUE INDEX context_compression_signals_active_idx
    ON context_compression_signals (project_id, model, action)
    WHERE cleared_at IS NULL;

-- A report refused by a signal bound. The marker suppresses all compression for
-- its task, or for the whole project, until an owner clears it.
CREATE TABLE context_compression_saturations (
    project_id TEXT NOT NULL,
    marker_seq INTEGER NOT NULL CHECK (marker_seq >= 1),
    scope TEXT NOT NULL CHECK (scope IN ('task', 'project')),
    task_id TEXT NOT NULL,
    model TEXT NOT NULL,
    action TEXT NOT NULL,
    actor TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    cleared_at INTEGER,
    cleared_by TEXT,
    PRIMARY KEY (project_id, marker_seq),
    CHECK ((cleared_at IS NULL) = (cleared_by IS NULL))
) STRICT;

CREATE UNIQUE INDEX context_compression_saturations_task_idx
    ON context_compression_saturations (project_id, task_id)
    WHERE cleared_at IS NULL AND scope = 'task';

CREATE UNIQUE INDEX context_compression_saturations_project_idx
    ON context_compression_saturations (project_id)
    WHERE cleared_at IS NULL AND scope = 'project';
