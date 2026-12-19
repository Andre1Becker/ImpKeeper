-- WP09 slice 5: compatibility assessments, provenance/trust records,
-- advisories/revocations, staged offline registry catalog entries, SDK
-- descriptors, developer-mode sessions and validations, and the WP10 extension
-- telemetry boundary. Eight new STRICT tables with three UPDATE-rejecting
-- triggers, the preserved append-only audit rebuild with the extended decision
-- set and no backfill. Records carry metadata, labels and counts only, never
-- package bodies, secrets or snapshot content.

CREATE TABLE extension_compatibility_assessments (
    assessment_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    install_seq INTEGER NOT NULL,
    install_scope TEXT NOT NULL CHECK (install_scope IN ('global', 'project')),
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    integrity_digest TEXT NOT NULL CHECK (length(integrity_digest) = 64),
    target TEXT NOT NULL CHECK (target IN (
        'hermes', 'claude_code', 'codex', 'opencode', 'openclaw',
        'agent_skills', 'mcp'
    )),
    target_version TEXT NOT NULL,
    definition_json TEXT NOT NULL,
    overall_label TEXT NOT NULL CHECK (overall_label IN (
        'fully_compatible', 'adapted', 'partially_compatible',
        'requires_configuration', 'unsupported', 'blocked'
    )),
    evidence_ref TEXT NOT NULL,
    assessed_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (project_id, install_seq, target, target_version),
    FOREIGN KEY (install_seq) REFERENCES extension_installs (install_seq)
) STRICT;

CREATE TABLE extension_provenance (
    provenance_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    install_seq INTEGER NOT NULL,
    install_scope TEXT NOT NULL CHECK (install_scope IN ('global', 'project')),
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    integrity_digest TEXT NOT NULL CHECK (length(integrity_digest) = 64),
    trust_class TEXT NOT NULL CHECK (trust_class IN (
        'built_in', 'verified', 'trusted_publisher', 'community', 'local',
        'modified', 'quarantined'
    )),
    source_kind TEXT NOT NULL CHECK (source_kind IN (
        'local_directory', 'archive', 'project_package', 'manual',
        'git_repository', 'registry'
    )),
    source_ref TEXT NOT NULL,
    revision TEXT NOT NULL,
    base_digest TEXT NOT NULL,
    dependency_provenance_json TEXT NOT NULL,
    license TEXT NOT NULL,
    signatures_json TEXT NOT NULL,
    publisher TEXT NOT NULL,
    local_edited INTEGER NOT NULL CHECK (local_edited IN (0, 1)),
    recorded_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (project_id, install_seq, integrity_digest),
    FOREIGN KEY (install_seq) REFERENCES extension_installs (install_seq)
) STRICT;

CREATE TABLE extension_advisories (
    advisory_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    advisory_scope TEXT NOT NULL CHECK (advisory_scope IN ('global', 'project')),
    project_id TEXT NOT NULL,
    advisory_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('advisory', 'revocation')),
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    integrity_digest TEXT NOT NULL,
    severity TEXT NOT NULL CHECK (severity IN (
        'info', 'low', 'medium', 'high', 'critical'
    )),
    reason TEXT NOT NULL,
    issuer TEXT NOT NULL,
    recorded_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (advisory_scope, project_id, advisory_id),
    CHECK (
        (advisory_scope = 'global' AND project_id = '')
        OR (advisory_scope = 'project' AND project_id <> '')
    ),
    CHECK (integrity_digest = '' OR length(integrity_digest) = 64)
) STRICT;

CREATE TRIGGER extension_advisories_no_update
BEFORE UPDATE ON extension_advisories
BEGIN
    SELECT RAISE(ABORT, 'extension_advisories_append_only');
END;

CREATE TABLE extension_registry_entries (
    registry_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    registry_source TEXT NOT NULL,
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    extension_type TEXT NOT NULL CHECK (extension_type IN (
        'skill', 'tool', 'plugin', 'mcp_server', 'hook', 'agent_template',
        'workflow_template', 'provider_adapter', 'context_processor',
        'output_filter', 'knowledge_connector', 'notification_connector',
        'evaluator', 'ui_extension', 'theme'
    )),
    name TEXT NOT NULL,
    description TEXT NOT NULL,
    author TEXT NOT NULL,
    license TEXT NOT NULL,
    trust_class TEXT NOT NULL CHECK (trust_class IN (
        'built_in', 'verified', 'trusted_publisher', 'community', 'local',
        'modified', 'quarantined'
    )),
    dependencies_json TEXT NOT NULL,
    permissions_json TEXT NOT NULL,
    tool_names_json TEXT NOT NULL,
    release_versions_json TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes BETWEEN 0 AND 33554432),
    context_overhead_tokens INTEGER NOT NULL CHECK (
        context_overhead_tokens BETWEEN 0 AND 100000
    ),
    definition_json TEXT NOT NULL,
    staged_by TEXT NOT NULL,
    staged_at INTEGER NOT NULL,
    UNIQUE (registry_source, extension_id, version)
) STRICT;

CREATE TABLE extension_sdk_descriptors (
    sdk_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    sdk TEXT NOT NULL CHECK (sdk IN ('protocol', 'typescript', 'python', 'rust')),
    protocol_version TEXT NOT NULL,
    capabilities_json TEXT NOT NULL,
    package_name TEXT NOT NULL,
    definition_json TEXT NOT NULL,
    staged_by TEXT NOT NULL,
    staged_at INTEGER NOT NULL,
    UNIQUE (sdk, protocol_version)
) STRICT;

CREATE TABLE extension_dev_sessions (
    session_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    session_id TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('active', 'stopped')),
    synthetic_credentials_json TEXT NOT NULL,
    mock_providers_json TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    stopped_at INTEGER,
    UNIQUE (project_id, session_id)
) STRICT;

CREATE TABLE extension_dev_validations (
    validation_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    session_seq INTEGER NOT NULL,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    session_id TEXT NOT NULL,
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    snapshot_digest TEXT NOT NULL,
    outcome TEXT NOT NULL CHECK (outcome IN ('ok', 'failed')),
    reason TEXT NOT NULL,
    file_count INTEGER NOT NULL CHECK (file_count BETWEEN 0 AND 256),
    permission_count INTEGER NOT NULL CHECK (permission_count BETWEEN 0 AND 32),
    estimated_context_tokens INTEGER NOT NULL CHECK (
        estimated_context_tokens BETWEEN 0 AND 100000
    ),
    validated_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    CHECK (snapshot_digest = '' OR length(snapshot_digest) = 64),
    FOREIGN KEY (session_seq) REFERENCES extension_dev_sessions (session_seq)
) STRICT;

CREATE TRIGGER extension_dev_validations_no_update
BEFORE UPDATE ON extension_dev_validations
BEGIN
    SELECT RAISE(ABORT, 'extension_dev_validations_append_only');
END;

CREATE TABLE extension_telemetry_events (
    telemetry_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    task_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN (
        'install', 'review', 'activation', 'load', 'catalog', 'exposure',
        'worker', 'mcp', 'hook', 'workflow', 'lockfile', 'registry',
        'dev_validation'
    )),
    outcome TEXT NOT NULL CHECK (outcome IN (
        'ok', 'refused', 'denied', 'timeout', 'cancelled', 'failed', 'waiting'
    )),
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    item_count INTEGER NOT NULL CHECK (item_count BETWEEN 0 AND 1000000),
    estimated_context_tokens INTEGER NOT NULL CHECK (
        estimated_context_tokens BETWEEN 0 AND 100000
    ),
    measurement_label TEXT NOT NULL CHECK (
        measurement_label IN ('measured', 'calculated', 'estimated')
    ),
    body_collected INTEGER NOT NULL CHECK (body_collected = 0),
    external_requests_issued INTEGER NOT NULL CHECK (external_requests_issued = 0),
    created_at INTEGER NOT NULL
) STRICT;

CREATE TRIGGER extension_telemetry_events_no_update
BEFORE UPDATE ON extension_telemetry_events
BEGIN
    SELECT RAISE(ABORT, 'extension_telemetry_events_append_only');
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
        'mcp_disconnect', 'hook_register', 'hook', 'template_define',
        'workflow_register', 'workflow_start', 'workflow_dispatch',
        'workflow_node', 'workflow_wait', 'workflow_cancel', 'workflow_finish',
        'compatibility', 'provenance', 'advisory', 'registry', 'sdk',
        'dev_session', 'dev_validate'
    )),
    reason TEXT NOT NULL,
    scope_kind TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    actor TEXT NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;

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
