-- WP18 slice 4a: tasks the owner started from a conversation. The task, its
-- checkpoints and its approvals stay in their own records; this is the link.
CREATE TABLE conversation_tasks (
    project_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    task_id TEXT NOT NULL PRIMARY KEY REFERENCES tasks (task_id),
    -- Number of turns the conversation held when the task was started.
    after_turn_no INTEGER NOT NULL CHECK (after_turn_no >= 0),
    created_at INTEGER NOT NULL,
    FOREIGN KEY (project_id, conversation_id)
        REFERENCES conversations (project_id, conversation_id)
);

CREATE INDEX conversation_tasks_conversation
    ON conversation_tasks (project_id, conversation_id);
