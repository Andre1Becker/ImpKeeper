-- WP08 beta D1: experience memory records. Rebuilds knowledge_records to add
-- the experience memory kind and three nullable experience columns while
-- preserving every existing column and row; no backfill.

CREATE TABLE knowledge_records_new (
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
    memory_kind TEXT NOT NULL DEFAULT 'fact' CHECK (memory_kind IN (
        'preference',
        'temporary_instruction',
        'convention',
        'procedure',
        'fact',
        'experience'
    )),
    experience_outcome TEXT CHECK (
        experience_outcome IS NULL
        OR experience_outcome IN ('verified_solution', 'failed_approach', 'root_cause')
    ),
    experience_root_cause TEXT CHECK (
        experience_root_cause IS NULL
        OR experience_root_cause IN (
            'reasoning',
            'capability',
            'context',
            'compression',
            'retrieval',
            'tool',
            'provider',
            'infrastructure',
            'authentication',
            'quota',
            'budget',
            'input',
            'planning',
            'verification',
            'policy',
            'external_dependency'
        )
    ),
    experience_max_age_seconds INTEGER CHECK (
        experience_max_age_seconds IS NULL
        OR experience_max_age_seconds BETWEEN 1 AND 31536000
    ),
    PRIMARY KEY (project_id, knowledge_id)
) STRICT;

INSERT INTO knowledge_records_new (
    project_id,
    knowledge_id,
    layer,
    scope_id,
    origin,
    title,
    content,
    verification,
    confidence_percent,
    sensitivity,
    retention,
    revision,
    sources,
    user_authored,
    created_at,
    updated_at,
    expires_at,
    memory_kind,
    experience_outcome,
    experience_root_cause,
    experience_max_age_seconds
)
SELECT
    project_id,
    knowledge_id,
    layer,
    scope_id,
    origin,
    title,
    content,
    verification,
    confidence_percent,
    sensitivity,
    retention,
    revision,
    sources,
    user_authored,
    created_at,
    updated_at,
    expires_at,
    memory_kind,
    NULL,
    NULL,
    NULL
FROM knowledge_records;

DROP TABLE knowledge_records;
ALTER TABLE knowledge_records_new RENAME TO knowledge_records;
