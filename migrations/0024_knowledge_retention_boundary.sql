-- WP08 slice 4: deletion, retention, redacted export and cross-project boundary.
-- Adds per-project retention policies, per-project boundary settings and an
-- append-only export audit table. No knowledge rows are backfilled and no
-- derived index row is rewritten.

CREATE TABLE knowledge_retention_policies (
    project_id TEXT NOT NULL PRIMARY KEY,
    session_ttl_seconds INTEGER NOT NULL CHECK (session_ttl_seconds BETWEEN 1 AND 31536000),
    task_ttl_seconds INTEGER NOT NULL CHECK (task_ttl_seconds BETWEEN 1 AND 31536000),
    project_ttl_seconds INTEGER NOT NULL CHECK (project_ttl_seconds BETWEEN 1 AND 31536000),
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE knowledge_boundary_settings (
    project_id TEXT NOT NULL PRIMARY KEY,
    opted_out INTEGER NOT NULL CHECK (opted_out IN (0, 1)),
    analytics_consent INTEGER NOT NULL CHECK (analytics_consent IN (0, 1)),
    updated_by TEXT NOT NULL CHECK (length(updated_by) BETWEEN 1 AND 128),
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE knowledge_export_audit (
    project_id TEXT NOT NULL,
    export_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('project', 'aggregate')),
    actor TEXT NOT NULL CHECK (length(actor) BETWEEN 1 AND 128),
    record_count INTEGER NOT NULL CHECK (record_count >= 0),
    excluded_count INTEGER NOT NULL CHECK (excluded_count >= 0),
    exported_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, export_id)
) STRICT;

CREATE TRIGGER knowledge_export_audit_no_update
BEFORE UPDATE ON knowledge_export_audit
BEGIN
    SELECT RAISE(ABORT, 'knowledge_export_audit_append_only');
END;

CREATE TRIGGER knowledge_export_audit_no_delete
BEFORE DELETE ON knowledge_export_audit
BEGIN
    SELECT RAISE(ABORT, 'knowledge_export_audit_append_only');
END;
