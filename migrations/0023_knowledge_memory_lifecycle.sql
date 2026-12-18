-- WP08 slice 3: memory lifecycle, provenance and promotion.
-- Adds memory_kind to knowledge_records (existing rows default to 'fact') and
-- the durable preference, approval-bound global-promotion and review tables.
-- No knowledge rows are backfilled and no derived index row is rewritten.

ALTER TABLE knowledge_records ADD COLUMN memory_kind TEXT NOT NULL DEFAULT 'fact'
    CHECK (memory_kind IN (
        'preference',
        'temporary_instruction',
        'convention',
        'procedure',
        'fact'
    ));

CREATE TABLE knowledge_preferences (
    project_id TEXT NOT NULL,
    preference_id TEXT NOT NULL,
    origin TEXT NOT NULL CHECK (origin IN ('explicit', 'inferred')),
    explicit INTEGER NOT NULL CHECK (explicit IN (0, 1)),
    text TEXT NOT NULL,
    repetitions INTEGER NOT NULL CHECK (repetitions BETWEEN 1 AND 1000),
    status TEXT NOT NULL CHECK (status IN (
        'ignored',
        'saved_for_project',
        'pending_global_promotion',
        'saved_globally',
        'declined'
    )),
    knowledge_id TEXT,
    promotion_request_id TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, preference_id)
) STRICT;

CREATE TABLE knowledge_promotion_requests (
    project_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    knowledge_id TEXT NOT NULL,
    target_knowledge_id TEXT NOT NULL,
    preference_id TEXT,
    origin TEXT NOT NULL CHECK (origin IN ('explicit', 'inferred')),
    status TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'declined')),
    approval_ref TEXT,
    created_at INTEGER NOT NULL,
    decided_at INTEGER,
    PRIMARY KEY (project_id, request_id)
) STRICT;

CREATE TABLE knowledge_review_requests (
    project_id TEXT NOT NULL,
    review_id TEXT NOT NULL,
    target_kind TEXT NOT NULL CHECK (target_kind IN ('sensitive_entry', 'quarantined_record')),
    knowledge_id TEXT NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN (
        'sensitivity_sensitive',
        'sensitivity_restricted',
        'misplaced_project_data'
    )),
    status TEXT NOT NULL CHECK (status IN ('pending', 'closed')),
    decision TEXT CHECK (decision IS NULL OR decision IN (
        'keep_restricted',
        'reclassify_internal',
        'delete_entry',
        'confirmed_misplaced',
        'deleted_misplaced'
    )),
    actor TEXT CHECK (actor IS NULL OR length(actor) BETWEEN 1 AND 128),
    created_at INTEGER NOT NULL,
    decided_at INTEGER,
    PRIMARY KEY (project_id, review_id)
) STRICT;
