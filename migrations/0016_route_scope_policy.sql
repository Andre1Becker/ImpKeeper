-- WP06 route-scope policy: durable route-mode/policy/pin/consent settings at
-- global, project, agent and task scope plus append-only route-selection
-- explanations. Forward-only; upgrade from schema version 15. No rows are
-- backfilled.

CREATE TABLE route_scope_settings (
    project_id TEXT NOT NULL,
    scope TEXT NOT NULL CHECK (scope IN ('global', 'project', 'agent', 'task')),
    scope_ref TEXT NOT NULL,
    route_mode TEXT NOT NULL CHECK (route_mode IN (
        'automatic', 'quality', 'balanced', 'economy',
        'subscription_first', 'local_first', 'manual', 'pinned'
    )),
    policy TEXT NOT NULL CHECK (policy IN (
        'local_only', 'approved_providers', 'standard', 'restricted', 'custom'
    )),
    local_only INTEGER NOT NULL CHECK (local_only IN (0, 1)),
    allowed_providers_json TEXT,
    pinned_provider TEXT,
    pinned_model TEXT,
    paid_fallback_authorized INTEGER CHECK (paid_fallback_authorized IN (0, 1)),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, scope, scope_ref)
) STRICT;

CREATE TABLE route_selection_explanations (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    seq INTEGER NOT NULL CHECK (seq >= 1),
    stack_json TEXT NOT NULL,
    effective_json TEXT NOT NULL,
    selected_provider TEXT,
    selected_model TEXT,
    selected_effort TEXT,
    evaluations_json TEXT NOT NULL,
    note TEXT NOT NULL,
    recorded_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, seq)
) STRICT;
