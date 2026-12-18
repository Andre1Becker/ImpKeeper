-- WP07 slice 4: append-only provider cache observations with labelled
-- provider-reported or estimated token measurements. No backfill of legacy
-- rows and no source content stored.

CREATE TABLE context_cache_observations (
    project_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    observation_seq INTEGER NOT NULL CHECK (observation_seq >= 1),
    label TEXT NOT NULL CHECK (label IN ('provider_reported', 'estimated')),
    cache_read_tokens INTEGER CHECK (cache_read_tokens IS NULL OR cache_read_tokens >= 0),
    cache_write_tokens INTEGER CHECK (cache_write_tokens IS NULL OR cache_write_tokens >= 0),
    uncached_input_tokens INTEGER CHECK (uncached_input_tokens IS NULL OR uncached_input_tokens >= 0),
    estimated_input_tokens INTEGER CHECK (estimated_input_tokens IS NULL OR estimated_input_tokens > 0),
    cache_hit_rate_percent INTEGER CHECK (
        cache_hit_rate_percent IS NULL OR (cache_hit_rate_percent BETWEEN 0 AND 100)
    ),
    prefix_sha256 TEXT NOT NULL CHECK (length(prefix_sha256) = 64),
    actor TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_id, observation_seq),
    CHECK (
        (label = 'provider_reported'
            AND cache_read_tokens IS NOT NULL
            AND cache_write_tokens IS NOT NULL
            AND uncached_input_tokens IS NOT NULL
            AND estimated_input_tokens IS NULL
            AND cache_hit_rate_percent IS NOT NULL)
        OR
        (label = 'estimated'
            AND cache_read_tokens IS NULL
            AND cache_write_tokens IS NULL
            AND uncached_input_tokens IS NULL
            AND estimated_input_tokens IS NOT NULL
            AND cache_hit_rate_percent IS NULL)
    )
) STRICT;
