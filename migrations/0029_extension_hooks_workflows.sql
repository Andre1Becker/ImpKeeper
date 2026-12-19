-- WP09 slice 4: hooks, agent templates and declarative workflows.
-- Seven new STRICT tables with UPDATE-rejecting history triggers, the two new
-- triggers and the extended append-only audit decision set. No backfill.

CREATE TABLE extension_hooks (
    hook_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    install_seq INTEGER NOT NULL,
    install_scope TEXT NOT NULL CHECK (install_scope IN ('global', 'project')),
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    hook_id TEXT NOT NULL,
    definition_json TEXT NOT NULL,
    definition_digest TEXT NOT NULL CHECK (length(definition_digest) = 64),
    priority INTEGER NOT NULL CHECK (priority BETWEEN 0 AND 1000),
    mode TEXT NOT NULL CHECK (mode IN ('sync', 'async')),
    events_json TEXT NOT NULL,
    registered_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (project_id, hook_id),
    FOREIGN KEY (install_seq) REFERENCES extension_installs (install_seq)
) STRICT;

CREATE TABLE extension_hook_invocations (
    invocation_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    hook_seq INTEGER NOT NULL,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    hook_id TEXT NOT NULL,
    event_kind TEXT NOT NULL CHECK (event_kind IN (
        'task', 'tool', 'file', 'checkpoint', 'session', 'provider',
        'agent', 'approval', 'extension'
    )),
    event_ref TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    origin TEXT NOT NULL CHECK (origin IN ('host', 'hook')),
    outcome TEXT NOT NULL CHECK (outcome IN (
        'allowed', 'denied', 'approval_required', 'timed_out', 'failed',
        'skipped_budget', 'duplicate', 'skipped_recursion'
    )),
    reason TEXT NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('', 'deny', 'require_approval')),
    duration_ms INTEGER NOT NULL CHECK (duration_ms BETWEEN 0 AND 60000),
    actor TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (hook_seq) REFERENCES extension_hooks (hook_seq)
) STRICT;

CREATE TRIGGER extension_hook_invocations_no_update
BEFORE UPDATE ON extension_hook_invocations
BEGIN
    SELECT RAISE(ABORT, 'extension_hook_invocations_append_only');
END;

CREATE TABLE extension_agent_templates (
    template_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    install_seq INTEGER NOT NULL,
    install_scope TEXT NOT NULL CHECK (install_scope IN ('global', 'project')),
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    template_id TEXT NOT NULL,
    definition_json TEXT NOT NULL,
    definition_digest TEXT NOT NULL CHECK (length(definition_digest) = 64),
    registered_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (project_id, template_id),
    FOREIGN KEY (install_seq) REFERENCES extension_installs (install_seq)
) STRICT;

CREATE TABLE extension_workflow_templates (
    workflow_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    install_seq INTEGER NOT NULL,
    install_scope TEXT NOT NULL CHECK (install_scope IN ('global', 'project')),
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    definition_json TEXT NOT NULL,
    definition_digest TEXT NOT NULL CHECK (length(definition_digest) = 64),
    registered_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (project_id, extension_id),
    FOREIGN KEY (install_seq) REFERENCES extension_installs (install_seq)
) STRICT;

CREATE TABLE extension_workflow_runs (
    run_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    install_seq INTEGER NOT NULL,
    install_scope TEXT NOT NULL CHECK (install_scope IN ('global', 'project')),
    extension_id TEXT NOT NULL,
    version TEXT NOT NULL,
    run_key TEXT NOT NULL,
    task_id TEXT NOT NULL,
    definition_digest TEXT NOT NULL CHECK (length(definition_digest) = 64),
    parameters_json TEXT NOT NULL,
    parameters_digest TEXT NOT NULL CHECK (length(parameters_digest) = 64),
    plan_json TEXT NOT NULL,
    max_concurrency INTEGER NOT NULL CHECK (max_concurrency BETWEEN 1 AND 4),
    budget_units_total INTEGER NOT NULL CHECK (budget_units_total BETWEEN 1 AND 1000000),
    budget_units_used INTEGER NOT NULL CHECK (
        budget_units_used >= 0 AND budget_units_used <= budget_units_total
    ),
    state TEXT NOT NULL CHECK (state IN (
        'pending', 'running', 'waiting_approval', 'completed', 'failed',
        'cancelled', 'budget_exhausted'
    )),
    created_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (project_id, run_key),
    UNIQUE (task_id),
    FOREIGN KEY (install_seq) REFERENCES extension_installs (install_seq)
) STRICT;

CREATE TABLE extension_workflow_nodes (
    node_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    run_seq INTEGER NOT NULL,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    node_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('tool', 'agent')),
    tool TEXT NOT NULL,
    operation TEXT NOT NULL,
    template TEXT NOT NULL,
    depends_on_json TEXT NOT NULL,
    conditions_json TEXT NOT NULL,
    optional INTEGER NOT NULL CHECK (optional IN (0, 1)),
    retries INTEGER NOT NULL CHECK (retries BETWEEN 0 AND 3),
    requires_approval INTEGER NOT NULL CHECK (requires_approval IN (0, 1)),
    checkpoint INTEGER NOT NULL CHECK (checkpoint IN (0, 1)),
    budget_units INTEGER NOT NULL CHECK (budget_units BETWEEN 1 AND 1000),
    state TEXT NOT NULL CHECK (state IN (
        'pending', 'dispatched', 'waiting_approval', 'pending_retry',
        'completed', 'failed', 'failed_optional', 'denied', 'cancelled',
        'skipped_dependency_failed', 'skipped_budget', 'skipped_cancelled',
        'skipped_condition'
    )),
    attempts INTEGER NOT NULL CHECK (attempts BETWEEN 0 AND 4),
    last_reason TEXT NOT NULL,
    evidence_digest TEXT NOT NULL CHECK (
        evidence_digest = '' OR length(evidence_digest) = 64
    ),
    updated_at INTEGER NOT NULL,
    UNIQUE (run_seq, node_id),
    FOREIGN KEY (run_seq) REFERENCES extension_workflow_runs (run_seq)
) STRICT;

CREATE TABLE extension_workflow_node_attempts (
    attempt_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    node_seq INTEGER NOT NULL,
    run_seq INTEGER NOT NULL,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    node_id TEXT NOT NULL,
    attempt INTEGER NOT NULL CHECK (attempt BETWEEN 1 AND 4),
    outcome TEXT NOT NULL CHECK (outcome IN (
        'completed', 'failed', 'denied', 'cancelled', 'timed_out'
    )),
    reason TEXT NOT NULL,
    evidence_digest TEXT NOT NULL CHECK (
        evidence_digest = '' OR length(evidence_digest) = 64
    ),
    actor TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (node_seq, attempt),
    FOREIGN KEY (node_seq) REFERENCES extension_workflow_nodes (node_seq)
) STRICT;

CREATE TRIGGER extension_workflow_node_attempts_no_update
BEFORE UPDATE ON extension_workflow_node_attempts
BEGIN
    SELECT RAISE(ABORT, 'extension_workflow_node_attempts_append_only');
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
        'workflow_node', 'workflow_wait', 'workflow_cancel', 'workflow_finish'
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
