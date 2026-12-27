-- WP18 slice 2: conversations of one project, their turns and the append-only
-- event log that live streams and reloads replay.
CREATE TABLE conversations (
    project_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    title TEXT NOT NULL CHECK (title <> ''),
    model TEXT,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, conversation_id)
);

CREATE TABLE conversation_turns (
    project_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    turn_no INTEGER NOT NULL CHECK (turn_no >= 1),
    role TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
    content TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('streaming', 'complete', 'cancelled', 'failed')),
    reason TEXT,
    model_id TEXT,
    model_version TEXT,
    input_tokens INTEGER,
    output_tokens INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, conversation_id, turn_no),
    FOREIGN KEY (project_id, conversation_id)
        REFERENCES conversations (project_id, conversation_id)
);

-- At most one reply runs per conversation.
CREATE UNIQUE INDEX conversation_turns_streaming
    ON conversation_turns (project_id, conversation_id) WHERE status = 'streaming';

CREATE TABLE conversation_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    turn_no INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('turn', 'delta')),
    payload TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX conversation_events_stream
    ON conversation_events (project_id, conversation_id, seq);
