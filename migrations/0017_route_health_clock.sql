-- WP06 slice 4: persistent route faults, explicitly configured active health
-- checks and a durable forward-only clock watermark. Forward-only, no backfill.

CREATE TABLE persistent_faults (
    project_id TEXT NOT NULL,
    breaker_key TEXT NOT NULL,
    failure_class TEXT NOT NULL CHECK (failure_class IN (
        'auth', 'permission', 'invalid_input', 'quota',
        'unavailable_model', 'malformed_response', 'context_or_tool'
    )),
    state TEXT NOT NULL CHECK (state IN ('open', 'corrected')),
    correction_note TEXT,
    recorded_at INTEGER NOT NULL,
    corrected_at INTEGER,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, breaker_key)
) STRICT;

CREATE TABLE active_health_configs (
    project_id TEXT NOT NULL,
    breaker_key TEXT NOT NULL,
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    interval_s INTEGER NOT NULL CHECK (interval_s BETWEEN 1 AND 86400),
    window_s INTEGER NOT NULL CHECK (window_s BETWEEN 60 AND 86400),
    max_probes_per_window INTEGER NOT NULL CHECK (max_probes_per_window BETWEEN 1 AND 32),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, breaker_key)
) STRICT;

CREATE TABLE active_health_probes (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL,
    breaker_key TEXT NOT NULL,
    reserved_at INTEGER NOT NULL,
    completed_at INTEGER,
    outcome TEXT CHECK (outcome IS NULL OR outcome IN ('success', 'failure')),
    failure_class TEXT,
    CHECK ((completed_at IS NULL AND outcome IS NULL AND failure_class IS NULL)
        OR (completed_at IS NOT NULL AND outcome IS NOT NULL))
);

CREATE UNIQUE INDEX active_health_probes_one_pending
    ON active_health_probes(project_id, breaker_key) WHERE completed_at IS NULL;
CREATE INDEX active_health_probes_window
    ON active_health_probes(project_id, breaker_key, reserved_at);

CREATE TABLE clock_watermark (
    name TEXT PRIMARY KEY,
    high_water INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;
