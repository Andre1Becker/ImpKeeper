-- WP05 per-task durability tables for the Round 22 Q279 impact budget:
-- `task_impact_actions` records the canonical declaration marker of every
-- admitted action (including an empty declaration) so resubmission is
-- idempotent and a changed declaration under the same action id conflicts;
-- `task_impact_ledger` records one append-only row per declared action,
-- impact kind and canonical value. Only `committed` actions and rows count as
-- confirmed impact; `proposed` actions and rows record an over-budget action
-- awaiting approval and never count toward the budget. Forward-only;
-- upgrading preserves every existing row and backfills nothing.
CREATE TABLE task_impact_actions (
    project_id TEXT NOT NULL CHECK (
        length(project_id) BETWEEN 1 AND 128
        AND project_id NOT GLOB '*[^A-Za-z0-9_.:-]*'
    ),
    task_id TEXT NOT NULL CHECK (
        length(task_id) BETWEEN 1 AND 128
        AND task_id NOT GLOB '*[^A-Za-z0-9_.:-]*'
    ),
    action_id TEXT NOT NULL CHECK (
        length(action_id) BETWEEN 1 AND 128
        AND action_id NOT GLOB '*[^A-Za-z0-9_.:-]*'
    ),
    declaration_json TEXT NOT NULL CHECK (
        length(declaration_json) BETWEEN 2 AND 16384
    ),
    state TEXT NOT NULL CHECK (state IN ('proposed', 'committed')),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
    PRIMARY KEY (project_id, task_id, action_id)
) STRICT;

CREATE TABLE task_impact_ledger (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL CHECK (
        length(project_id) BETWEEN 1 AND 128
        AND project_id NOT GLOB '*[^A-Za-z0-9_.:-]*'
    ),
    task_id TEXT NOT NULL CHECK (
        length(task_id) BETWEEN 1 AND 128
        AND task_id NOT GLOB '*[^A-Za-z0-9_.:-]*'
    ),
    action_id TEXT NOT NULL CHECK (
        length(action_id) BETWEEN 1 AND 128
        AND action_id NOT GLOB '*[^A-Za-z0-9_.:-]*'
    ),
    impact_kind TEXT NOT NULL CHECK (
        impact_kind IN ('changed_file', 'external_effect', 'target')
    ),
    impact_value TEXT NOT NULL CHECK (
        length(impact_value) BETWEEN 1 AND 512
        AND impact_value NOT GLOB '*[^A-Za-z0-9_.:/@+-]*'
    ),
    state TEXT NOT NULL CHECK (state IN ('proposed', 'committed')),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
    UNIQUE (project_id, task_id, action_id, impact_kind, impact_value)
) STRICT;

CREATE INDEX task_impact_ledger_task_idx
    ON task_impact_ledger (project_id, task_id, state, impact_kind);
