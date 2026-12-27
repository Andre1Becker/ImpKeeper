-- WP05 reversible worktree file changes (Round 22 Q275, ADR 0182): intent and
-- inverse of one file change, recorded before the file is touched.
-- Forward-only; backfills nothing. The preimage is dropped once reverted.
CREATE TABLE task_file_changes (
    change_seq INTEGER PRIMARY KEY,
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    change_id TEXT NOT NULL,
    root TEXT NOT NULL,
    rel_path TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('create', 'replace', 'delete')),
    preimage BLOB CHECK (preimage IS NULL OR length(preimage) <= 1048576),
    pre_digest TEXT,
    pre_mode INTEGER,
    post_digest TEXT,
    state TEXT NOT NULL CHECK (state IN ('intent', 'applied', 'reverting', 'reverted')),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (project_id, change_id),
    CHECK ((kind = 'create') = (pre_digest IS NULL)),
    CHECK ((kind = 'delete') = (post_digest IS NULL))
) STRICT;

-- Keyed on the joined path, so overlapping roots name the same file.
CREATE INDEX task_file_changes_path_idx
    ON task_file_changes (project_id, rtrim(root, '/') || '/' || rel_path, change_seq);
