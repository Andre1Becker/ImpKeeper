-- WP18 slice 1: agent profiles and projects. `projects.slug` is the project id
-- used by tasks; no foreign key from `tasks`, so existing ids stay valid.
CREATE TABLE agent_profiles (
    slug TEXT PRIMARY KEY COLLATE NOCASE CHECK (length(slug) BETWEEN 1 AND 64),
    name TEXT NOT NULL CHECK (name <> ''),
    instructions TEXT NOT NULL,
    preferred_model TEXT,
    autonomy_level TEXT NOT NULL CHECK (autonomy_level IN
        ('observer', 'assistant', 'developer', 'operator', 'autonomous')),
    created_at INTEGER NOT NULL
);

CREATE TABLE projects (
    slug TEXT PRIMARY KEY COLLATE NOCASE CHECK (length(slug) BETWEEN 1 AND 64),
    name TEXT NOT NULL CHECK (name <> ''),
    root_path TEXT NOT NULL CHECK (root_path <> ''),
    policy_preset TEXT NOT NULL CHECK (policy_preset IN
        ('local_only', 'approved_providers', 'standard', 'restricted', 'custom')),
    data_class TEXT NOT NULL CHECK (data_class = 'confidential'),
    agent_profile TEXT NOT NULL REFERENCES agent_profiles (slug),
    created_at INTEGER NOT NULL
);
