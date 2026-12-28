-- Beta S4 (Round 25 Q309): persistent owner overrides of the autonomy level.
-- Profile records keep their creation level; a row here applies until cleared.
CREATE TABLE autonomy_overrides (
    scope TEXT NOT NULL CHECK (scope IN ('project', 'profile')),
    slug TEXT NOT NULL COLLATE NOCASE CHECK (length(slug) BETWEEN 1 AND 64),
    level TEXT NOT NULL CHECK (level IN
        ('observer', 'assistant', 'developer', 'operator', 'autonomous')),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (scope, slug)
) STRICT;
