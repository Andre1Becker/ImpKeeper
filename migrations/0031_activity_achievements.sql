-- WP17 first slice: profile-scoped app events (owner interactions, restart
-- recovery records, achievement unlocks), the profile-wide achievement unlock
-- set and the per-profile unseen-notice mark. Three new STRICT tables; the
-- app-event log and the unlock set are append-only, the notice mark advances
-- monotonically. No rows are backfilled.

CREATE TABLE app_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    profile_id TEXT NOT NULL CHECK (profile_id <> ''),
    type TEXT NOT NULL CHECK (type IN (
        'owner_interaction_recorded',
        'restart_recovery_recorded',
        'achievement_unlocked'
    )),
    payload_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    schema_version INTEGER NOT NULL CHECK (schema_version = 1)
) STRICT;

CREATE INDEX app_events_profile_seq_idx ON app_events (profile_id, seq);

CREATE TRIGGER app_events_no_update
BEFORE UPDATE ON app_events
BEGIN
    SELECT RAISE(ABORT, 'app_events_append_only');
END;

CREATE TRIGGER app_events_no_delete
BEFORE DELETE ON app_events
BEGIN
    SELECT RAISE(ABORT, 'app_events_append_only');
END;

CREATE TABLE achievement_unlocks (
    profile_id TEXT NOT NULL CHECK (profile_id <> ''),
    goal_id TEXT NOT NULL CHECK (goal_id IN (
        'first-light',
        'steady-hands',
        'four-desks',
        'team-lead',
        'long-haul',
        'pass-the-baton',
        'look-before-leaping',
        'within-budget',
        'another-road',
        'steering-wheel',
        'receipt-reader',
        'night-shift',
        'curious-colleague',
        'fine-print',
        'red-button',
        'clean-recovery',
        'time-traveller'
    )),
    unlocked_at INTEGER NOT NULL CHECK (unlocked_at >= 0),
    PRIMARY KEY (profile_id, goal_id)
) STRICT;

CREATE TRIGGER achievement_unlocks_no_update
BEFORE UPDATE ON achievement_unlocks
BEGIN
    SELECT RAISE(ABORT, 'achievement_unlocks_append_only');
END;

CREATE TRIGGER achievement_unlocks_no_delete
BEFORE DELETE ON achievement_unlocks
BEGIN
    SELECT RAISE(ABORT, 'achievement_unlocks_append_only');
END;

CREATE TABLE achievement_notice_state (
    profile_id TEXT PRIMARY KEY CHECK (profile_id <> ''),
    seen_through_seq INTEGER NOT NULL CHECK (seen_through_seq >= 0),
    updated_at INTEGER NOT NULL
) STRICT;
