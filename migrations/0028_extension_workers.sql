-- WP09 slice 3: executable extension workers and MCP server registration.
-- Four new STRICT tables (worker runs, MCP servers, MCP health checks, MCP
-- calls) with UPDATE-rejecting history triggers and the extended append-only
-- audit decision set. No backfill of legacy rows.

CREATE TABLE extension_worker_runs (
    run_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    install_seq INTEGER NOT NULL,
    install_scope TEXT NOT NULL CHECK (install_scope IN ('global', 'project')),
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    scope_kind TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    entry_point_kind TEXT NOT NULL CHECK (entry_point_kind IN ('script', 'executable')),
    entry_point_path TEXT NOT NULL,
    input_names_json TEXT NOT NULL,
    input_digest TEXT NOT NULL CHECK (length(input_digest) = 64),
    env_names_json TEXT NOT NULL,
    credential_names_json TEXT NOT NULL,
    config_keys_json TEXT NOT NULL,
    timeout_seconds INTEGER NOT NULL CHECK (timeout_seconds BETWEEN 1 AND 60),
    outcome TEXT NOT NULL CHECK (outcome IN (
        'ok', 'failed', 'timeout', 'cancelled', 'waiting', 'denied'
    )),
    reason TEXT NOT NULL,
    worker_started INTEGER NOT NULL CHECK (worker_started IN (0, 1)),
    worker_stopped INTEGER NOT NULL CHECK (worker_stopped IN (0, 1)),
    output_digest TEXT NOT NULL CHECK (
        output_digest = '' OR length(output_digest) = 64
    ),
    output_size INTEGER NOT NULL CHECK (output_size BETWEEN 0 AND 4096),
    actor TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (install_seq) REFERENCES extension_installs (install_seq)
) STRICT;

CREATE TRIGGER extension_worker_runs_no_update
BEFORE UPDATE ON extension_worker_runs
BEGIN
    SELECT RAISE(ABORT, 'extension_worker_runs_append_only');
END;

CREATE TABLE extension_mcp_servers (
    server_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    install_seq INTEGER NOT NULL,
    install_scope TEXT NOT NULL CHECK (install_scope IN ('global', 'project')),
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    server_id TEXT NOT NULL,
    transport_kind TEXT NOT NULL CHECK (
        transport_kind IN ('stdio', 'streamable_http')
    ),
    transport_ref TEXT NOT NULL,
    timeout_seconds INTEGER NOT NULL CHECK (timeout_seconds BETWEEN 1 AND 60),
    permission_digest TEXT NOT NULL CHECK (length(permission_digest) = 64),
    state TEXT NOT NULL CHECK (state IN ('registered', 'disconnected')),
    approval_ref TEXT NOT NULL,
    registered_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (project_id, server_id),
    FOREIGN KEY (install_seq) REFERENCES extension_installs (install_seq)
) STRICT;

CREATE TABLE extension_mcp_health_checks (
    check_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    server_seq INTEGER NOT NULL,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    server_id TEXT NOT NULL,
    outcome TEXT NOT NULL CHECK (outcome IN (
        'ok', 'failed', 'timeout', 'cancelled', 'unavailable', 'denied'
    )),
    reason TEXT NOT NULL,
    connected INTEGER NOT NULL CHECK (connected IN (0, 1)),
    tools_count INTEGER NOT NULL CHECK (tools_count BETWEEN 0 AND 32),
    checked_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (server_seq) REFERENCES extension_mcp_servers (server_seq)
) STRICT;

CREATE TRIGGER extension_mcp_health_checks_no_update
BEFORE UPDATE ON extension_mcp_health_checks
BEGIN
    SELECT RAISE(ABORT, 'extension_mcp_health_checks_append_only');
END;

CREATE TABLE extension_mcp_calls (
    call_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    server_seq INTEGER NOT NULL,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    server_id TEXT NOT NULL,
    tool_name TEXT NOT NULL,
    arguments_digest TEXT NOT NULL CHECK (length(arguments_digest) = 64),
    outcome TEXT NOT NULL CHECK (outcome IN (
        'ok', 'tool_error', 'failed', 'timeout', 'cancelled', 'unavailable', 'denied'
    )),
    reason TEXT NOT NULL,
    is_error INTEGER NOT NULL CHECK (is_error IN (0, 1)),
    output_digest TEXT NOT NULL CHECK (
        output_digest = '' OR length(output_digest) = 64
    ),
    output_size INTEGER NOT NULL CHECK (output_size BETWEEN 0 AND 65536),
    called_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (server_seq) REFERENCES extension_mcp_servers (server_seq)
) STRICT;

CREATE TRIGGER extension_mcp_calls_no_update
BEFORE UPDATE ON extension_mcp_calls
BEGIN
    SELECT RAISE(ABORT, 'extension_mcp_calls_append_only');
END;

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
        'refusal', 'cache', 'lock', 'reproduce', 'rollback', 'block', 'notify',
        'worker', 'mcp_register', 'mcp_connect', 'mcp_health', 'mcp_call',
        'mcp_disconnect'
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
