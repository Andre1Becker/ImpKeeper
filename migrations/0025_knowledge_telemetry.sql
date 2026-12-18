-- WP08 slice 5: append-only project-scoped index and retrieval telemetry
-- observations for WP10. Counts, labels and flags only: no query text,
-- excerpts, titles, content, paths or sources. No backfill of legacy rows.

CREATE TABLE knowledge_index_telemetry (
    project_id TEXT NOT NULL,
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id TEXT,
    branch TEXT NOT NULL,
    worktree TEXT NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('index', 'rebuild', 'prune', 'freshness')),
    entry_count INTEGER NOT NULL CHECK (entry_count >= 0),
    file_count INTEGER NOT NULL CHECK (file_count >= 0),
    symbol_count INTEGER NOT NULL CHECK (symbol_count >= 0),
    exclusion_count INTEGER NOT NULL CHECK (exclusion_count >= 0),
    invalidation_count INTEGER NOT NULL CHECK (invalidation_count >= 0),
    fresh INTEGER CHECK (fresh IS NULL OR fresh IN (0, 1)),
    created_at INTEGER NOT NULL,
    CHECK (
        (action = 'freshness' AND fresh IS NOT NULL)
        OR (action <> 'freshness' AND fresh IS NULL)
    )
) STRICT;

CREATE INDEX knowledge_index_telemetry_project_seq_idx
    ON knowledge_index_telemetry (project_id, seq);

CREATE TRIGGER knowledge_index_telemetry_no_update
BEFORE UPDATE ON knowledge_index_telemetry
BEGIN
    SELECT RAISE(ABORT, 'knowledge_telemetry_append_only');
END;

CREATE TABLE knowledge_retrieval_telemetry (
    project_id TEXT NOT NULL,
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id TEXT,
    query_length INTEGER NOT NULL CHECK (query_length BETWEEN 1 AND 512),
    kinds TEXT NOT NULL,
    returned_count INTEGER NOT NULL CHECK (returned_count >= 0),
    estimated_tokens INTEGER NOT NULL CHECK (estimated_tokens >= 0),
    token_budget INTEGER NOT NULL CHECK (token_budget BETWEEN 64 AND 100000),
    max_results INTEGER NOT NULL CHECK (max_results BETWEEN 1 AND 32),
    skipped_quarantined_count INTEGER NOT NULL CHECK (skipped_quarantined_count >= 0),
    skipped_global_count INTEGER NOT NULL CHECK (skipped_global_count >= 0),
    skipped_expired_count INTEGER NOT NULL CHECK (skipped_expired_count >= 0),
    skipped_sensitive_count INTEGER NOT NULL CHECK (skipped_sensitive_count >= 0),
    skipped_restricted_count INTEGER NOT NULL CHECK (skipped_restricted_count >= 0),
    deduplicated_count INTEGER NOT NULL CHECK (deduplicated_count >= 0),
    budget_exhausted INTEGER NOT NULL CHECK (budget_exhausted IN (0, 1)),
    result_limit_reached INTEGER NOT NULL CHECK (result_limit_reached IN (0, 1)),
    authorized_sensitive INTEGER NOT NULL CHECK (authorized_sensitive IN (0, 1)),
    semantic_state TEXT NOT NULL CHECK (semantic_state IN ('disabled', 'scorer_missing', 'fixture_semantic_scorer')),
    external_requests_issued INTEGER NOT NULL CHECK (external_requests_issued = 0),
    created_at INTEGER NOT NULL
) STRICT;

CREATE INDEX knowledge_retrieval_telemetry_project_seq_idx
    ON knowledge_retrieval_telemetry (project_id, seq);

CREATE TRIGGER knowledge_retrieval_telemetry_no_update
BEFORE UPDATE ON knowledge_retrieval_telemetry
BEGIN
    SELECT RAISE(ABORT, 'knowledge_telemetry_append_only');
END;
