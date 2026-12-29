-- Disclosure profile of a provider route model (Q278, ADR 0195). A missing row
-- or an `unknown` value carries no project data.
CREATE TABLE provider_disclosure_profiles (
    provider TEXT NOT NULL,
    account_id TEXT NOT NULL,
    model_id TEXT NOT NULL,
    model_version TEXT NOT NULL,
    region TEXT NOT NULL CHECK (length(region) BETWEEN 1 AND 64),
    retention TEXT NOT NULL CHECK (length(retention) BETWEEN 1 AND 64),
    training_use TEXT NOT NULL CHECK (training_use IN ('none', 'used', 'unknown')),
    source TEXT NOT NULL CHECK (length(source) BETWEEN 1 AND 200),
    source_date TEXT NOT NULL CHECK (length(source_date) BETWEEN 1 AND 10),
    recorded_at INTEGER NOT NULL,
    PRIMARY KEY (provider, account_id, model_id, model_version)
) STRICT;
