-- WP08 slice 2: scope-keyed derived index tables. Rebuilds
-- project_index_entries, project_index_state and knowledge_exclusions with
-- (project_id, branch, worktree, ...) keys so branch/worktree indexes coexist.
-- Existing schema-21 derived rows keep their recorded scope; knowledge records
-- and the append-only deletion log are unchanged and no knowledge is backfilled.

-- A schema-21 exclusion row always belongs to a project whose index state was
-- written in the same transaction; an orphan exclusion cannot be assigned a
-- scope, so fail the migration closed instead of silently dropping it.
CREATE TEMP TABLE knowledge_scope_migration_guard (
    orphan_exclusions INTEGER NOT NULL CHECK (orphan_exclusions = 0)
);
INSERT INTO knowledge_scope_migration_guard (orphan_exclusions)
SELECT COUNT(*) FROM knowledge_exclusions e
LEFT JOIN project_index_state s ON s.project_id = e.project_id
WHERE s.project_id IS NULL;
DROP TABLE knowledge_scope_migration_guard;

ALTER TABLE project_index_entries RENAME TO project_index_entries_v21;
ALTER TABLE project_index_state RENAME TO project_index_state_v21;
ALTER TABLE knowledge_exclusions RENAME TO knowledge_exclusions_v21;

CREATE TABLE project_index_entries (
    project_id TEXT NOT NULL,
    entry_id TEXT NOT NULL,
    path TEXT NOT NULL,
    language TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('file', 'symbol')),
    symbol_kind TEXT,
    symbol_name TEXT,
    signature TEXT,
    line INTEGER CHECK (line IS NULL OR line >= 1),
    imports TEXT NOT NULL,
    content TEXT NOT NULL,
    content_sha256 TEXT NOT NULL CHECK (length(content_sha256) = 64),
    revision TEXT NOT NULL,
    branch TEXT NOT NULL,
    worktree TEXT NOT NULL,
    pending_edit INTEGER NOT NULL CHECK (pending_edit IN (0, 1)),
    is_test INTEGER NOT NULL CHECK (is_test IN (0, 1)),
    citation TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, branch, worktree, entry_id)
) STRICT;

CREATE TABLE project_index_state (
    project_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    worktree TEXT NOT NULL,
    revision TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, branch, worktree)
) STRICT;

CREATE TABLE knowledge_exclusions (
    project_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    worktree TEXT NOT NULL,
    path TEXT NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN (
        'generated',
        'dependency',
        'cache',
        'sensitive',
        'explicit'
    )),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, branch, worktree, path)
) STRICT;

INSERT INTO project_index_entries
    (project_id, entry_id, path, language, kind, symbol_kind, symbol_name,
     signature, line, imports, content, content_sha256, revision, branch,
     worktree, pending_edit, is_test, citation, updated_at)
SELECT project_id, entry_id, path, language, kind, symbol_kind, symbol_name,
       signature, line, imports, content, content_sha256, revision, branch,
       worktree, pending_edit, is_test, citation, updated_at
FROM project_index_entries_v21;

INSERT INTO project_index_state
    (project_id, branch, worktree, revision, updated_at)
SELECT project_id, branch, worktree, revision, updated_at
FROM project_index_state_v21;

INSERT INTO knowledge_exclusions
    (project_id, branch, worktree, path, reason, updated_at)
SELECT e.project_id, s.branch, s.worktree, e.path, e.reason, e.updated_at
FROM knowledge_exclusions_v21 e
JOIN project_index_state_v21 s ON s.project_id = e.project_id;

DROP TABLE project_index_entries_v21;
DROP TABLE project_index_state_v21;
DROP TABLE knowledge_exclusions_v21;
