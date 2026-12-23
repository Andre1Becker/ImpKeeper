-- Provider-declared plan quota usage window label on quota snapshots
-- (Round 29 Q335). Forward-only; existing snapshot rows keep a NULL
-- window_label and no rows are backfilled. The label is a bounded provider
-- period token such as `5h` or `Weekly`.

ALTER TABLE quota_snapshots ADD COLUMN window_label TEXT
    CHECK (window_label IS NULL OR (length(window_label) BETWEEN 1 AND 16
        AND window_label NOT GLOB '*[^A-Za-z0-9_-]*'));
