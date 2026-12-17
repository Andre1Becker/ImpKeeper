-- Nested delegation slots under one fenced parent task attempt.
-- Existing rows are root slots: parent_slot NULL and depth 1.
ALTER TABLE task_delegations ADD COLUMN parent_slot TEXT;
ALTER TABLE task_delegations ADD COLUMN depth INTEGER NOT NULL DEFAULT 1 CHECK (depth IN (1, 2));
CREATE INDEX idx_task_delegations_parent ON task_delegations (project_id, task_id, parent_slot);
