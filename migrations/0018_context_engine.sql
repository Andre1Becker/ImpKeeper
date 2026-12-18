-- WP07 slice 1: context-engine retention and rotation. Project-scoped
-- retained redacted artifacts, per-task semantic-compression counters and
-- append-only rotation records. No backfill of legacy rows.

CREATE TABLE context_artifacts (
    project_id TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    category TEXT NOT NULL CHECK (category IN (
        'git', 'rust', 'javascript', 'python', 'builds', 'containers',
        'linux_commands', 'logs', 'search', 'structured_data', 'databases',
        'browser', 'infrastructure', 'mcp', 'unknown'
    )),
    representation TEXT NOT NULL CHECK (representation IN ('text', 'json')),
    content TEXT,
    sha256 TEXT NOT NULL,
    byte_len INTEGER NOT NULL CHECK (byte_len >= 0),
    availability TEXT NOT NULL CHECK (availability IN ('available', 'expired')),
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, artifact_id),
    CHECK (expires_at > created_at),
    CHECK ((availability = 'available' AND content IS NOT NULL)
        OR (availability = 'expired' AND content IS NULL))
) STRICT;

CREATE INDEX context_artifacts_project_idx
    ON context_artifacts (project_id, created_at, artifact_id);

CREATE TABLE context_rotation_state (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    compression_requests INTEGER NOT NULL CHECK (compression_requests BETWEEN 0 AND 3),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id)
) STRICT;

CREATE TABLE context_rotations (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    rotation_seq INTEGER NOT NULL CHECK (rotation_seq >= 1),
    reason TEXT NOT NULL CHECK (reason IN (
        'fourth_compression_request', 'persistent_pressure',
        'missed_instructions', 'rediscovery', 'quality_loss',
        'unsuitable_model', 'provider_change', 'shift_in_work', 'manual'
    )),
    compression_requests INTEGER NOT NULL CHECK (compression_requests BETWEEN 0 AND 4),
    tokens_before INTEGER NOT NULL CHECK (tokens_before >= 0),
    tokens_after INTEGER NOT NULL CHECK (tokens_after >= 0),
    actor TEXT NOT NULL,
    note TEXT,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, rotation_seq)
) STRICT;
