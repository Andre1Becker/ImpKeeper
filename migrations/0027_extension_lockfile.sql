-- WP09 slice 2: extension lockfile, offline package cache, blocked
-- versions, update notifications and the extended append-only audit decision
-- set. No backfill of legacy rows: upgraded databases keep every extension
-- row and gain empty new tables.

CREATE TABLE extension_cache_entries (
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    integrity_digest TEXT NOT NULL CHECK (length(integrity_digest) = 64),
    permission_digest TEXT NOT NULL CHECK (length(permission_digest) = 64),
    extension_type TEXT NOT NULL CHECK (extension_type IN (
        'skill', 'tool', 'plugin', 'mcp_server', 'hook', 'agent_template',
        'workflow_template', 'provider_adapter', 'context_processor',
        'output_filter', 'knowledge_connector', 'notification_connector',
        'evaluator', 'ui_extension', 'theme'
    )),
    manifest_json TEXT NOT NULL,
    instruction_body TEXT NOT NULL,
    rendition_digest TEXT NOT NULL CHECK (length(rendition_digest) = 64),
    file_count INTEGER NOT NULL CHECK (file_count BETWEEN 0 AND 256),
    cached_by TEXT NOT NULL,
    cached_at INTEGER NOT NULL,
    PRIMARY KEY (extension_id, version, integrity_digest)
) STRICT;

CREATE TABLE extension_cache_files (
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    integrity_digest TEXT NOT NULL CHECK (length(integrity_digest) = 64),
    path TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    kind TEXT NOT NULL CHECK (kind IN (
        'instructions', 'reference', 'script', 'template', 'asset', 'other'
    )),
    PRIMARY KEY (extension_id, version, integrity_digest, path),
    FOREIGN KEY (extension_id, version, integrity_digest)
        REFERENCES extension_cache_entries (extension_id, version, integrity_digest)
) STRICT;

CREATE TABLE extension_lock_revisions (
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    revision INTEGER NOT NULL CHECK (revision >= 1),
    lock_json TEXT NOT NULL,
    revision_digest TEXT NOT NULL CHECK (length(revision_digest) = 64),
    written_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, revision)
) STRICT;

CREATE TRIGGER extension_lock_revisions_no_update
BEFORE UPDATE ON extension_lock_revisions
BEGIN
    SELECT RAISE(ABORT, 'extension_lock_revisions_append_only');
END;

CREATE TABLE extension_version_blocks (
    block_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    block_scope TEXT NOT NULL CHECK (block_scope IN ('global', 'project')),
    project_id TEXT NOT NULL,
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    integrity_digest TEXT NOT NULL CHECK (
        integrity_digest = '' OR length(integrity_digest) = 64
    ),
    reason TEXT NOT NULL,
    blocked_by TEXT NOT NULL,
    blocked_at INTEGER NOT NULL,
    CHECK (
        (block_scope = 'global' AND project_id = '')
        OR (block_scope = 'project' AND project_id <> '')
    ),
    UNIQUE (block_scope, project_id, extension_id, version, integrity_digest)
) STRICT;

CREATE TABLE extension_update_notifications (
    notification_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    extension_id TEXT NOT NULL,
    from_version TEXT NOT NULL,
    to_version TEXT NOT NULL,
    integrity_digest TEXT NOT NULL CHECK (length(integrity_digest) = 64),
    permission_digest TEXT NOT NULL CHECK (length(permission_digest) = 64),
    permission_diff_json TEXT NOT NULL,
    checked_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (project_id, extension_id, from_version, to_version, integrity_digest)
) STRICT;

-- Rebuild the append-only audit table to extend the decision CHECK while
-- preserving every existing row, the index and the UPDATE-rejecting trigger.
CREATE TABLE extension_audit_new (
    audit_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL,
    install_scope TEXT NOT NULL CHECK (install_scope IN ('global', 'project')),
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    decision TEXT NOT NULL CHECK (decision IN (
        'install', 'review', 'activate', 'deactivate', 'revoke', 'load',
        'refusal', 'cache', 'lock', 'reproduce', 'rollback', 'block', 'notify'
    )),
    reason TEXT NOT NULL,
    scope_kind TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    actor TEXT NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;

-- Preserve the AUTOINCREMENT high-water mark across the table rebuild: rows
-- may have been deleted earlier (project deletion), so sqlite_sequence can
-- exceed the maximum preserved audit_seq.
CREATE TEMP TABLE extension_audit_seq_guard AS
    SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'extension_audit'), 0) AS seq;

INSERT INTO extension_audit_new
    (audit_seq, project_id, install_scope, extension_id, version, decision,
     reason, scope_kind, scope_id, actor, created_at)
SELECT audit_seq, project_id, install_scope, extension_id, version, decision,
       reason, scope_kind, scope_id, actor, created_at
FROM extension_audit;

DROP TABLE extension_audit;

ALTER TABLE extension_audit_new RENAME TO extension_audit;

UPDATE sqlite_sequence
   SET seq = MAX(seq, (SELECT seq FROM extension_audit_seq_guard))
 WHERE name = 'extension_audit';
INSERT INTO sqlite_sequence (name, seq)
SELECT 'extension_audit', (SELECT seq FROM extension_audit_seq_guard)
 WHERE NOT EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'extension_audit')
   AND (SELECT seq FROM extension_audit_seq_guard) > 0;
DROP TABLE extension_audit_seq_guard;

CREATE INDEX extension_audit_project_seq_idx
    ON extension_audit (project_id, audit_seq);

CREATE TRIGGER extension_audit_no_update
BEFORE UPDATE ON extension_audit
BEGIN
    SELECT RAISE(ABORT, 'extension_audit_append_only');
END;
