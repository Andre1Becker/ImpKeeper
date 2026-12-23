-- Durable WP02 approval store: pending, approved, denied, invalidated,
-- consumed and expired approval records bound to the canonical scope hash,
-- exact scope fields, risk tier, credential scope, one-time flag and explicit
-- decision/expiry state columns. Forward-only; upgrading preserves every
-- existing row and backfills nothing.
CREATE TABLE approvals (
    seq INTEGER PRIMARY KEY CHECK (seq >= 1),
    id TEXT NOT NULL UNIQUE CHECK (
        length(id) BETWEEN 1 AND 64
        AND id NOT GLOB '*[^A-Za-z0-9_.:-]*'
    ),
    project_id TEXT NOT NULL CHECK (
        length(project_id) BETWEEN 1 AND 128
        AND project_id NOT GLOB '*[^A-Za-z0-9_.:-]*'
    ),
    task_id TEXT NOT NULL CHECK (
        length(task_id) BETWEEN 0 AND 128
        AND task_id NOT GLOB '*[^A-Za-z0-9_.:-]*'
    ),
    tool TEXT NOT NULL CHECK (
        length(tool) BETWEEN 1 AND 128
        AND tool NOT GLOB '*[^A-Za-z0-9_.:-]*'
    ),
    operation TEXT NOT NULL CHECK (
        length(operation) BETWEEN 1 AND 128
        AND operation NOT GLOB '*[^A-Za-z0-9_.:-]*'
    ),
    target TEXT NOT NULL CHECK (
        length(target) BETWEEN 1 AND 1024
        AND target NOT GLOB '*[^A-Za-z0-9_.:/@+-]*'
    ),
    parameters_json TEXT NOT NULL CHECK (
        length(parameters_json) BETWEEN 2 AND 65536
    ),
    credential_scope_json TEXT NOT NULL CHECK (
        length(credential_scope_json) BETWEEN 2 AND 4096
    ),
    risk TEXT NOT NULL CHECK (
        risk IN ('R0Observe', 'R1Low', 'R2Modify', 'R3Sensitive', 'R4Critical')
    ),
    scope_hash TEXT NOT NULL CHECK (
        length(scope_hash) = 64
        AND scope_hash NOT GLOB '*[^0-9a-f]*'
    ),
    status TEXT NOT NULL CHECK (
        status IN ('pending', 'approved', 'denied', 'invalidated', 'consumed', 'expired')
    ),
    one_time INTEGER NOT NULL CHECK (one_time IN (0, 1)),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    expires_at INTEGER CHECK (expires_at IS NULL OR expires_at >= 0),
    decided_at INTEGER CHECK (decided_at IS NULL OR decided_at >= 0),
    decided_by TEXT CHECK (
        decided_by IS NULL
        OR (length(decided_by) BETWEEN 1 AND 128
            AND decided_by NOT GLOB '*[^A-Za-z0-9_.:-]*')
    ),
    high_assurance INTEGER NOT NULL CHECK (high_assurance IN (0, 1)),
    invalidated_at INTEGER CHECK (invalidated_at IS NULL OR invalidated_at >= 0),
    invalidated_reason TEXT CHECK (
        invalidated_reason IS NULL
        OR (length(invalidated_reason) BETWEEN 1 AND 64
            AND invalidated_reason NOT GLOB '*[^A-Za-z0-9_.:-]*')
    ),
    consumed_at INTEGER CHECK (consumed_at IS NULL OR consumed_at >= 0),
    expired_at INTEGER CHECK (expired_at IS NULL OR expired_at >= 0),
    CHECK (
        (status = 'pending'
            AND decided_at IS NULL AND decided_by IS NULL AND high_assurance = 0
            AND invalidated_at IS NULL AND invalidated_reason IS NULL
            AND consumed_at IS NULL AND expired_at IS NULL)
        OR (status = 'approved'
            AND decided_at IS NOT NULL AND decided_by IS NOT NULL
            AND invalidated_at IS NULL AND invalidated_reason IS NULL
            AND consumed_at IS NULL AND expired_at IS NULL)
        OR (status = 'denied'
            AND decided_at IS NOT NULL AND decided_by IS NULL AND high_assurance = 0
            AND invalidated_at IS NULL AND invalidated_reason IS NULL
            AND consumed_at IS NULL AND expired_at IS NULL)
        OR (status = 'invalidated'
            AND decided_at IS NULL AND decided_by IS NULL AND high_assurance = 0
            AND invalidated_at IS NOT NULL AND invalidated_reason IS NOT NULL
            AND consumed_at IS NULL AND expired_at IS NULL)
        OR (status = 'consumed'
            AND decided_at IS NULL AND decided_by IS NULL AND high_assurance = 0
            AND invalidated_at IS NULL AND invalidated_reason IS NULL
            AND consumed_at IS NOT NULL AND expired_at IS NULL)
        OR (status = 'expired'
            AND decided_at IS NULL AND decided_by IS NULL AND high_assurance = 0
            AND invalidated_at IS NULL AND invalidated_reason IS NULL
            AND consumed_at IS NULL AND expired_at IS NOT NULL)
    )
) STRICT;

CREATE INDEX approvals_scope_hash_idx ON approvals (scope_hash, seq);
CREATE INDEX approvals_status_idx ON approvals (status, seq);
