-- WP09 slice 1: extension registry. Installs record package identity,
-- integrity and requested permissions without running package code and
-- without granting anything. Reviews, activations and the append-only audit
-- are separate rows. File rows hold inventory metadata only (path, size,
-- SHA-256, kind), never file content. No backfill of legacy rows.

CREATE TABLE extension_installs (
    install_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    install_scope TEXT NOT NULL CHECK (install_scope IN ('global', 'project')),
    project_id TEXT NOT NULL,
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    extension_type TEXT NOT NULL CHECK (extension_type IN (
        'skill', 'tool', 'plugin', 'mcp_server', 'hook', 'agent_template',
        'workflow_template', 'provider_adapter', 'context_processor',
        'output_filter', 'knowledge_connector', 'notification_connector',
        'evaluator', 'ui_extension', 'theme'
    )),
    integrity_digest TEXT NOT NULL CHECK (length(integrity_digest) = 64),
    permission_digest TEXT NOT NULL CHECK (length(permission_digest) = 64),
    origin_kind TEXT NOT NULL CHECK (origin_kind IN (
        'local_directory', 'archive', 'project_package', 'manual'
    )),
    state TEXT NOT NULL CHECK (state IN ('installed_disabled', 'disabled')),
    manifest_json TEXT NOT NULL,
    instruction_body TEXT NOT NULL,
    file_count INTEGER NOT NULL CHECK (file_count BETWEEN 0 AND 256),
    installed_by TEXT NOT NULL,
    installed_at INTEGER NOT NULL,
    CHECK (
        (install_scope = 'global' AND project_id = '')
        OR (install_scope = 'project' AND project_id <> '')
    ),
    UNIQUE (install_scope, project_id, extension_id, version)
) STRICT;

CREATE TABLE extension_files (
    install_seq INTEGER NOT NULL REFERENCES extension_installs (install_seq),
    path TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    kind TEXT NOT NULL CHECK (kind IN (
        'instructions', 'reference', 'script', 'template', 'asset', 'other'
    )),
    PRIMARY KEY (install_seq, path)
) STRICT;

CREATE TABLE extension_reviews (
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    install_seq INTEGER NOT NULL REFERENCES extension_installs (install_seq),
    permission_digest TEXT NOT NULL CHECK (length(permission_digest) = 64),
    approval_ref TEXT NOT NULL CHECK (approval_ref <> ''),
    reviewed_by TEXT NOT NULL,
    reviewed_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, install_seq)
) STRICT;

CREATE TABLE extension_activations (
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    install_seq INTEGER NOT NULL REFERENCES extension_installs (install_seq),
    scope_kind TEXT NOT NULL CHECK (scope_kind IN (
        'project', 'agent', 'workflow', 'task', 'session', 'request'
    )),
    scope_id TEXT NOT NULL CHECK (scope_id <> ''),
    state TEXT NOT NULL CHECK (state IN ('active', 'deactivated', 'revoked')),
    approval_ref TEXT,
    updated_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, install_seq, scope_kind, scope_id),
    CHECK (scope_kind <> 'project' OR scope_id = project_id),
    CHECK (state <> 'active' OR approval_ref IS NOT NULL)
) STRICT;

CREATE TABLE extension_audit (
    audit_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL,
    install_scope TEXT NOT NULL CHECK (install_scope IN ('global', 'project')),
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    decision TEXT NOT NULL CHECK (decision IN (
        'install', 'review', 'activate', 'deactivate', 'revoke', 'load', 'refusal'
    )),
    reason TEXT NOT NULL,
    scope_kind TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    actor TEXT NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;

CREATE INDEX extension_audit_project_seq_idx
    ON extension_audit (project_id, audit_seq);

CREATE TRIGGER extension_audit_no_update
BEFORE UPDATE ON extension_audit
BEGIN
    SELECT RAISE(ABORT, 'extension_audit_append_only');
END;
