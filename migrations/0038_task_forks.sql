-- WP05 checkpoint fork (Round 22 Q275): the link from a forked task to its
-- origin, the root of its fork family and the host-supplied worktree
-- reference. Forward-only; backfills nothing.
CREATE TABLE task_forks (
    task_id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    origin_task_id TEXT NOT NULL,
    root_task_id TEXT NOT NULL,
    checkpoint_version INTEGER NOT NULL CHECK (checkpoint_version >= 1),
    worktree_ref TEXT NOT NULL CHECK (length(worktree_ref) BETWEEN 1 AND 256),
    created_at INTEGER NOT NULL,
    UNIQUE (project_id, worktree_ref)
) STRICT;

CREATE INDEX task_forks_family_idx ON task_forks (project_id, root_task_id);
