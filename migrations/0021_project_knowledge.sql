-- WP08 slice 1: project-scoped knowledge records, derived index entries,
-- index state, exclusions and an append-only deletion log. No backfill of
-- legacy rows; knowledge content is redacted before persistence and derived
-- index entries are always rebuilt from authoritative project sources.

CREATE TABLE knowledge_records (
    project_id TEXT NOT NULL,
    knowledge_id TEXT NOT NULL,
    layer TEXT NOT NULL CHECK (layer IN (
        'global_memory',
        'project_knowledge',
        'retained_task_state',
        'temporary_session_context',
        'agent_assignment_context',
        'retained_artifact'
    )),
    scope_id TEXT NOT NULL,
    origin TEXT NOT NULL CHECK (origin IN ('explicit', 'inferred')),
    title TEXT NOT NULL,
    content TEXT NOT NULL,
    verification TEXT NOT NULL CHECK (verification IN (
        'unverified',
        'verified',
        'contradicted',
        'stale'
    )),
    confidence_percent INTEGER NOT NULL CHECK (confidence_percent BETWEEN 0 AND 100),
    sensitivity TEXT NOT NULL CHECK (sensitivity IN (
        'public',
        'internal',
        'sensitive',
        'restricted'
    )),
    retention TEXT NOT NULL CHECK (retention IN (
        'session',
        'task',
        'project',
        'persistent'
    )),
    revision INTEGER NOT NULL CHECK (revision >= 1),
    sources TEXT NOT NULL,
    user_authored INTEGER NOT NULL CHECK (user_authored IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    expires_at INTEGER,
    PRIMARY KEY (project_id, knowledge_id)
) STRICT;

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
    PRIMARY KEY (project_id, entry_id)
) STRICT;

CREATE TABLE project_index_state (
    project_id TEXT PRIMARY KEY,
    branch TEXT NOT NULL,
    worktree TEXT NOT NULL,
    revision TEXT NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE knowledge_exclusions (
    project_id TEXT NOT NULL,
    path TEXT NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN (
        'generated',
        'dependency',
        'cache',
        'sensitive',
        'explicit'
    )),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, path)
) STRICT;

CREATE TABLE knowledge_deletion_log (
    project_id TEXT NOT NULL,
    knowledge_id TEXT NOT NULL,
    layer TEXT NOT NULL,
    actor TEXT NOT NULL CHECK (length(actor) BETWEEN 1 AND 128),
    authorized INTEGER NOT NULL CHECK (authorized IN (0, 1)),
    deleted_at INTEGER NOT NULL
) STRICT;

CREATE TRIGGER knowledge_deletion_log_no_update
BEFORE UPDATE ON knowledge_deletion_log
BEGIN
    SELECT RAISE(ABORT, 'knowledge_deletion_log_append_only');
END;

CREATE TRIGGER knowledge_deletion_log_no_delete
BEFORE DELETE ON knowledge_deletion_log
BEGIN
    SELECT RAISE(ABORT, 'knowledge_deletion_log_append_only');
END;
