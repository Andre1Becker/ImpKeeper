-- First-run setup record (WP01, Round 25 Q297/Q300, setup contracts).
CREATE TABLE setup_record (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    record_version INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    activated_at INTEGER
);

CREATE TABLE setup_steps (
    step TEXT PRIMARY KEY CHECK (step IN
        ('deployment_mode', 'owner_authentication', 'vault', 'agent_profiles', 'projects')),
    detail TEXT NOT NULL,
    completed_at INTEGER NOT NULL
);
