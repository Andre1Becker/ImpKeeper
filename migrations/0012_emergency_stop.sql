-- Global persistent emergency stop with append-only activation/release history
-- and halted-task/trigger snapshots; rows are never deleted and no rows are
-- backfilled by the migration.
CREATE TABLE emergency_stop_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    version INTEGER NOT NULL CHECK (version >= 1),
    stop_epoch INTEGER NOT NULL CHECK (stop_epoch >= 1),
    last_actor TEXT NOT NULL,
    activated_at INTEGER,
    released_at INTEGER,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE emergency_stop_history (
    version INTEGER PRIMARY KEY CHECK (version >= 1),
    action TEXT NOT NULL CHECK (action IN ('activated', 'released')),
    actor TEXT NOT NULL,
    stop_epoch INTEGER NOT NULL CHECK (stop_epoch >= 1),
    recorded_at INTEGER NOT NULL
) STRICT;

CREATE TABLE emergency_stop_halted_tasks (
    stop_epoch INTEGER NOT NULL,
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    status_at_stop TEXT NOT NULL,
    PRIMARY KEY (stop_epoch, project_id, task_id)
) STRICT;

CREATE TABLE emergency_stop_halted_triggers (
    stop_epoch INTEGER NOT NULL,
    project_id TEXT NOT NULL,
    trigger_id TEXT NOT NULL,
    PRIMARY KEY (stop_epoch, project_id, trigger_id)
) STRICT;

CREATE TABLE emergency_stop_release_selections (
    stop_epoch INTEGER NOT NULL,
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('release', 'control')),
    PRIMARY KEY (stop_epoch, project_id, task_id)
) STRICT;
