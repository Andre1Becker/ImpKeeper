-- WP07 slice 3: context profiles. Global, project, agent and task scope
-- profile settings with narrowing precedence. No backfill of legacy rows.

CREATE TABLE context_profiles (
    scope TEXT NOT NULL CHECK (scope IN ('global', 'project', 'agent', 'task')),
    project_id TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    profile TEXT NOT NULL CHECK (profile IN (
        'automatic', 'maximum_quality', 'balanced', 'economy', 'local_only',
        'coding', 'research', 'infrastructure', 'debug', 'custom'
    )),
    settings TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (scope, project_id, scope_id)
) STRICT;
