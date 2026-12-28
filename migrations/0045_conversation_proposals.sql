-- WP18 slice 5a: a task a model reply proposed. It grants nothing; `task_id`
-- is set once, when the owner starts a task naming the proposal.
CREATE TABLE conversation_proposals (
    project_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    -- The assistant turn that proposed it; at most one proposal per turn.
    turn_no INTEGER NOT NULL,
    goal TEXT NOT NULL CHECK (goal <> ''),
    created_at INTEGER NOT NULL,
    task_id TEXT REFERENCES tasks (task_id),
    PRIMARY KEY (project_id, conversation_id, turn_no),
    FOREIGN KEY (project_id, conversation_id, turn_no)
        REFERENCES conversation_turns (project_id, conversation_id, turn_no)
);
