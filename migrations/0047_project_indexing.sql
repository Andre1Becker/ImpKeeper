-- WP01 slice 13: the Q304 knowledge indexing opt-in, JSON {include, exclude}.
-- NULL: not opted in. Stored only; nothing reads the patterns yet.
ALTER TABLE projects ADD COLUMN indexing TEXT;
