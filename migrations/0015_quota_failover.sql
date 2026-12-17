-- Durable quota/limit snapshots, atomic reservation/settlement ledger,
-- failover decision explanations and circuit-breaker state for WP06.
-- Snapshots and decision records are append-only; reservation rows are
-- updated in place between their fixed states (reserved -> settled/released)
-- and never deleted. No rows are backfilled.

CREATE TABLE quota_snapshots (
    project_id TEXT NOT NULL,
    scope TEXT NOT NULL CHECK (scope IN (
        'global', 'provider', 'account', 'project', 'task', 'subagent',
        'optimization', 'daily', 'monthly')),
    scope_ref TEXT NOT NULL,
    window TEXT NOT NULL CHECK (window IN (
        'request', 'token', 'concurrency', 'model', 'account', 'daily',
        'session', 'weekly', 'subscription')),
    seq INTEGER NOT NULL CHECK (seq >= 1),
    label TEXT NOT NULL CHECK (label IN ('reported', 'calculated', 'estimated', 'unknown')),
    limit_value INTEGER,
    used_value INTEGER,
    reset_at INTEGER,
    recorded_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, scope, scope_ref, window, seq),
    CHECK ((label = 'unknown' AND limit_value IS NULL AND used_value IS NULL)
        OR (label <> 'unknown' AND limit_value IS NOT NULL AND limit_value > 0
            AND used_value IS NOT NULL AND used_value >= 0)),
    CHECK (label <> 'unknown' OR reset_at IS NULL)
) STRICT;

CREATE TABLE quota_reservations (
    project_id TEXT NOT NULL,
    reservation_id TEXT NOT NULL,
    line INTEGER NOT NULL CHECK (line >= 0 AND line <= 7),
    scope TEXT NOT NULL CHECK (scope IN (
        'global', 'provider', 'account', 'project', 'task', 'subagent',
        'optimization', 'daily', 'monthly')),
    scope_ref TEXT NOT NULL,
    window TEXT NOT NULL CHECK (window IN (
        'request', 'token', 'concurrency', 'model', 'account', 'daily',
        'session', 'weekly', 'subscription')),
    amount INTEGER NOT NULL CHECK (amount >= 1),
    state TEXT NOT NULL CHECK (state IN ('reserved', 'settled', 'released')),
    actual_amount INTEGER,
    created_at INTEGER NOT NULL,
    resolved_at INTEGER,
    PRIMARY KEY (project_id, reservation_id, line),
    CHECK ((state = 'reserved' AND actual_amount IS NULL AND resolved_at IS NULL)
        OR (state = 'settled' AND actual_amount IS NOT NULL AND actual_amount >= 0
            AND resolved_at IS NOT NULL)
        OR (state = 'released' AND actual_amount = 0 AND resolved_at IS NOT NULL))
) STRICT;

CREATE TABLE failover_decisions (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    seq INTEGER NOT NULL CHECK (seq >= 1),
    failure_class TEXT NOT NULL CHECK (failure_class IN (
        'auth', 'permission', 'invalid_input', 'throttling', 'quota', 'network',
        'outage', 'unavailable_model', 'malformed_response', 'context_or_tool')),
    route_mode TEXT NOT NULL CHECK (route_mode IN (
        'automatic', 'quality', 'balanced', 'economy', 'subscription_first',
        'local_first', 'manual', 'pinned')),
    policy TEXT NOT NULL CHECK (policy IN (
        'local_only', 'approved_providers', 'standard', 'restricted', 'custom')),
    selected_provider TEXT,
    selected_model TEXT,
    selected_effort TEXT,
    threshold_stage TEXT NOT NULL CHECK (threshold_stage IN (
        'normal', 'prepare_alternatives', 'prepare_checkpoint', 'move_new_work',
        'exhausted')),
    paid_fallback_authorized INTEGER NOT NULL CHECK (paid_fallback_authorized IN (0, 1)),
    paid_fallback_billed INTEGER NOT NULL CHECK (paid_fallback_billed IN (0, 1)),
    exclusions_json TEXT NOT NULL,
    note TEXT NOT NULL CHECK (length(note) <= 256),
    recorded_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, seq),
    CHECK ((selected_provider IS NULL AND selected_model IS NULL)
        OR (selected_provider IS NOT NULL AND selected_model IS NOT NULL)),
    CHECK (selected_provider IS NOT NULL OR selected_effort IS NULL),
    CHECK (paid_fallback_billed <= paid_fallback_authorized)
) STRICT;

CREATE TABLE circuit_breaker_state (
    project_id TEXT NOT NULL,
    breaker_key TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('closed', 'open', 'half_open')),
    consecutive_failures INTEGER NOT NULL CHECK (consecutive_failures >= 0),
    open_until INTEGER,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, breaker_key),
    CHECK ((state = 'open' AND open_until IS NOT NULL)
        OR (state <> 'open' AND open_until IS NULL))
) STRICT;
