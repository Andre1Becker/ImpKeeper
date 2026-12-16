-- WP03 provider schema: capability catalog snapshots, per-model consent,
-- model discovery notifications, experimental route accounts and project
-- provider constraints. Forward-only; upgrade from schema version 2.

CREATE TABLE provider_catalog_snapshots (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    provider TEXT NOT NULL,
    account_id TEXT NOT NULL,
    model_id TEXT NOT NULL,
    model_version TEXT NOT NULL,
    source TEXT NOT NULL,
    fetched_at INTEGER NOT NULL,
    capabilities_json TEXT NOT NULL
);

CREATE INDEX provider_catalog_latest_idx
    ON provider_catalog_snapshots (provider, account_id, model_id, model_version, fetched_at);

CREATE TABLE model_consent (
    provider TEXT NOT NULL,
    account_id TEXT NOT NULL,
    model_id TEXT NOT NULL,
    model_version TEXT NOT NULL,
    decision TEXT NOT NULL CHECK (decision IN ('enabled', 'not_now', 'declined')),
    decided_at INTEGER NOT NULL,
    PRIMARY KEY (provider, account_id, model_id, model_version)
);

CREATE TABLE model_notifications (
    provider TEXT NOT NULL,
    account_id TEXT NOT NULL,
    model_id TEXT NOT NULL,
    model_version TEXT NOT NULL,
    first_notified_at INTEGER NOT NULL,
    PRIMARY KEY (provider, account_id, model_id, model_version)
);

CREATE TABLE provider_account_routes (
    provider TEXT NOT NULL,
    account_id TEXT NOT NULL,
    route_class TEXT NOT NULL CHECK (route_class IN ('official', 'experimental')),
    experimental_opt_in INTEGER NOT NULL DEFAULT 0 CHECK (experimental_opt_in IN (0, 1)),
    permission_status TEXT NOT NULL,
    recorded_at INTEGER NOT NULL,
    PRIMARY KEY (provider, account_id, route_class)
);

CREATE TABLE project_provider_constraints (
    project_id TEXT PRIMARY KEY,
    local_only INTEGER NOT NULL DEFAULT 0 CHECK (local_only IN (0, 1)),
    allowed_providers_json TEXT,
    pinned_model_id TEXT,
    pinned_model_version TEXT,
    spending_limit_eur REAL,
    updated_at INTEGER NOT NULL
);
