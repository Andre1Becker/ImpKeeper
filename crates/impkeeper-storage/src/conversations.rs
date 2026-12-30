//! Conversations of one project (WP18 slice 2, conversation contracts).
//!
//! Every change of a turn appends its event in the same transaction, so the
//! event log and the stored turns cannot diverge. Events are never pruned.

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::Serialize;
use serde_json::{Value, json};

use crate::db::Database;
use crate::emergency_stop::require_emergency_not_active;
use crate::error::StorageError;

pub const MAX_CONVERSATIONS_PER_PROJECT: i64 = 200;
pub const MAX_TURNS_PER_CONVERSATION: i64 = 500;
pub const MAX_TASKS_PER_CONVERSATION: i64 = 32;
/// Events returned by one [`Database::conversation_events`] call.
pub const CONVERSATION_EVENT_PAGE: i64 = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Conversation {
    pub conversation_id: String,
    pub project_id: String,
    pub title: String,
    /// Model chosen for this conversation; `None` follows the agent profile.
    pub model: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Turn {
    pub turn_no: i64,
    pub role: String,
    pub content: String,
    pub status: String,
    pub reason: Option<String>,
    pub model: Option<String>,
    pub model_version: Option<String>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    /// The task this reply proposed, if any.
    pub proposal: Option<TurnProposal>,
}

/// A task a model reply proposed. It grants nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TurnProposal {
    pub goal: String,
    /// The task the owner started from it.
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConversationEvent {
    pub seq: i64,
    pub turn_no: i64,
    pub kind: String,
    pub data: Value,
}

/// A task started from a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationTask {
    pub task_id: String,
    /// Turns the conversation held when the task was started.
    pub after_turn_no: i64,
    pub created_at: i64,
}

/// How a streaming assistant turn ends.
#[derive(Debug, Clone, Default)]
pub struct TurnEnd<'a> {
    pub status: &'a str,
    pub reason: Option<&'a str>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    /// Goal of a proposed task; stored only with a `complete` turn. The
    /// caller has validated and screened it.
    pub proposal: Option<&'a str>,
}

const TURN_SELECT: &str = "SELECT turn_no, role, content, status, reason, model_id,
    model_version, input_tokens, output_tokens, t.created_at, updated_at, p.goal, p.task_id
    FROM conversation_turns t
    LEFT JOIN conversation_proposals p USING (project_id, conversation_id, turn_no)
    WHERE project_id = ?1 AND conversation_id = ?2";

fn turn_from_row(row: &Row<'_>) -> rusqlite::Result<Turn> {
    Ok(Turn {
        turn_no: row.get(0)?,
        role: row.get(1)?,
        content: row.get(2)?,
        status: row.get(3)?,
        reason: row.get(4)?,
        model: row.get(5)?,
        model_version: row.get(6)?,
        input_tokens: row.get(7)?,
        output_tokens: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
        proposal: match row.get::<_, Option<String>>(11)? {
            Some(goal) => Some(TurnProposal {
                goal,
                task_id: row.get(12)?,
            }),
            None => None,
        },
    })
}

fn conversation_from_row(row: &Row<'_>) -> rusqlite::Result<Conversation> {
    Ok(Conversation {
        conversation_id: row.get(0)?,
        project_id: row.get(1)?,
        title: row.get(2)?,
        model: row.get(3)?,
        created_at: row.get(4)?,
    })
}

fn load_turn(
    conn: &Connection,
    project_id: &str,
    conversation_id: &str,
    turn_no: i64,
) -> Result<Turn, rusqlite::Error> {
    conn.query_row(
        &format!("{TURN_SELECT} AND turn_no = ?3"),
        params![project_id, conversation_id, turn_no],
        turn_from_row,
    )
}

fn append_event(
    conn: &Connection,
    project_id: &str,
    conversation_id: &str,
    turn_no: i64,
    kind: &str,
    data: &Value,
    now: i64,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO conversation_events
             (project_id, conversation_id, turn_no, kind, payload, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            project_id,
            conversation_id,
            turn_no,
            kind,
            data.to_string(),
            now
        ],
    )?;
    Ok(())
}

/// Links a task to the conversation; refused at the task limit.
fn link_task_tx(
    conn: &Connection,
    project_id: &str,
    conversation_id: &str,
    task_id: &str,
    now: i64,
) -> Result<(), StorageError> {
    let inserted = conn.execute(
        "INSERT INTO conversation_tasks
             (project_id, conversation_id, task_id, after_turn_no, created_at)
         SELECT ?1, ?2, ?3,
             (SELECT COUNT(*) FROM conversation_turns
              WHERE project_id = ?1 AND conversation_id = ?2), ?4
         WHERE (SELECT COUNT(*) FROM conversation_tasks
                WHERE project_id = ?1 AND conversation_id = ?2) < ?5",
        params![
            project_id,
            conversation_id,
            task_id,
            now,
            MAX_TASKS_PER_CONVERSATION
        ],
    )?;
    if inserted == 0 {
        return Err(StorageError::Conversation("task_limit"));
    }
    Ok(())
}

/// Ends a streaming turn with its proposal and event; `None` when the turn
/// does not stream.
fn finish_turn_tx(
    conn: &Connection,
    project_id: &str,
    conversation_id: &str,
    turn_no: i64,
    end: &TurnEnd<'_>,
    now: i64,
) -> Result<Option<Turn>, StorageError> {
    let updated = conn.execute(
        "UPDATE conversation_turns SET status = ?4, reason = ?5,
             input_tokens = ?6, output_tokens = ?7, updated_at = ?8
         WHERE project_id = ?1 AND conversation_id = ?2 AND turn_no = ?3
             AND status = 'streaming'",
        params![
            project_id,
            conversation_id,
            turn_no,
            end.status,
            end.reason,
            end.input_tokens,
            end.output_tokens,
            now
        ],
    )?;
    if updated == 0 {
        return Ok(None);
    }
    if let (Some(goal), "complete") = (end.proposal, end.status) {
        conn.execute(
            "INSERT INTO conversation_proposals
                 (project_id, conversation_id, turn_no, goal, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![project_id, conversation_id, turn_no, goal, now],
        )?;
    }
    let turn = load_turn(conn, project_id, conversation_id, turn_no)?;
    append_event(
        conn,
        project_id,
        conversation_id,
        turn_no,
        "turn",
        &json!(turn),
        now,
    )?;
    Ok(Some(turn))
}

impl Database {
    /// `Ok(false)` when the project already holds the maximum.
    pub fn create_conversation(&mut self, record: &Conversation) -> Result<bool, StorageError> {
        let inserted = self.conn.execute(
            "INSERT INTO conversations (project_id, conversation_id, title, model, created_at)
             SELECT ?1, ?2, ?3, ?4, ?5
             WHERE (SELECT COUNT(*) FROM conversations WHERE project_id = ?1) < ?6",
            params![
                record.project_id,
                record.conversation_id,
                record.title,
                record.model,
                record.created_at,
                MAX_CONVERSATIONS_PER_PROJECT
            ],
        )?;
        Ok(inserted == 1)
    }

    pub fn conversation(
        &self,
        project_id: &str,
        conversation_id: &str,
    ) -> Result<Option<Conversation>, StorageError> {
        Ok(self
            .conn
            .query_row(
                "SELECT conversation_id, project_id, title, model, created_at
                 FROM conversations WHERE project_id = ?1 AND conversation_id = ?2",
                params![project_id, conversation_id],
                conversation_from_row,
            )
            .optional()?)
    }

    /// The project's conversations, newest first.
    pub fn list_conversations(&self, project_id: &str) -> Result<Vec<Conversation>, StorageError> {
        let mut statement = self.conn.prepare(
            "SELECT conversation_id, project_id, title, model, created_at
             FROM conversations WHERE project_id = ?1
             ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = statement.query_map([project_id], conversation_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// All turns in order and the sequence of the latest event, read in one
    /// transaction so a stream opened after that sequence misses nothing.
    pub fn conversation_snapshot(
        &self,
        project_id: &str,
        conversation_id: &str,
    ) -> Result<(Vec<Turn>, i64), StorageError> {
        let tx = self.conn.unchecked_transaction()?;
        let turns = {
            let mut statement = tx.prepare(&format!("{TURN_SELECT} ORDER BY turn_no"))?;
            let rows = statement.query_map(params![project_id, conversation_id], turn_from_row)?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let seq = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM conversation_events
             WHERE project_id = ?1 AND conversation_id = ?2",
            params![project_id, conversation_id],
            |row| row.get(0),
        )?;
        Ok((turns, seq))
    }

    /// Submits a goal task and links it to the conversation in one
    /// transaction. Refused while the emergency stop is active, and, like
    /// [`Database::create_task_with_goal`], for a task id that exists.
    /// `proposal_turn_no` marks that turn's proposal as started by this task;
    /// a proposal that is absent or already started refuses everything.
    #[allow(clippy::too_many_arguments)]
    pub fn create_conversation_task(
        &mut self,
        project_id: &str,
        conversation_id: &str,
        task_id: &str,
        goal: &str,
        proposal_turn_no: Option<i64>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(), StorageError> {
        self.submit_goal_task(project_id, task_id, goal, clock, redactor, |tx, now| {
            require_emergency_not_active(tx)?;
            link_task_tx(tx, project_id, conversation_id, task_id, now)?;
            let Some(turn_no) = proposal_turn_no else {
                return Ok(());
            };
            let marked = tx.execute(
                "UPDATE conversation_proposals SET task_id = ?4
                 WHERE project_id = ?1 AND conversation_id = ?2 AND turn_no = ?3
                     AND task_id IS NULL",
                params![project_id, conversation_id, turn_no, task_id],
            )?;
            let turn = load_turn(tx, project_id, conversation_id, turn_no).optional()?;
            let turn = turn
                .filter(|turn| turn.proposal.is_some())
                .ok_or(StorageError::Conversation("unknown_proposal"))?;
            if marked == 0 {
                return Err(StorageError::Conversation("proposal_started"));
            }
            append_event(
                tx,
                project_id,
                conversation_id,
                turn_no,
                "turn",
                &json!(turn),
                now,
            )?;
            Ok(())
        })?;
        Ok(())
    }

    /// The tasks started from this conversation, oldest first.
    pub fn conversation_tasks(
        &self,
        project_id: &str,
        conversation_id: &str,
    ) -> Result<Vec<ConversationTask>, StorageError> {
        let mut statement = self.conn.prepare(
            "SELECT task_id, after_turn_no, created_at FROM conversation_tasks
             WHERE project_id = ?1 AND conversation_id = ?2 ORDER BY rowid",
        )?;
        let rows = statement.query_map(params![project_id, conversation_id], |row| {
            Ok(ConversationTask {
                task_id: row.get(0)?,
                after_turn_no: row.get(1)?,
                created_at: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The conversation that started this task, if any.
    pub fn task_conversation(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Option<String>, StorageError> {
        let mut statement = self.conn.prepare(
            "SELECT conversation_id FROM conversation_tasks
             WHERE project_id = ?1 AND task_id = ?2 ORDER BY rowid LIMIT 1",
        )?;
        let mut rows = statement.query_map(params![project_id, task_id], |row| row.get(0))?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    /// Stores a user message and opens the assistant turn that answers it.
    /// Refused while the emergency stop is active. `model` is also kept on the
    /// conversation when `remember_model` is set.
    #[allow(clippy::too_many_arguments)]
    pub fn begin_exchange(
        &mut self,
        project_id: &str,
        conversation_id: &str,
        text: &str,
        model: &str,
        model_version: &str,
        remember_model: bool,
        now: i64,
    ) -> Result<(Turn, Turn), StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_emergency_not_active(&tx)?;
        let (last, running): (i64, i64) = tx.query_row(
            "SELECT COALESCE(MAX(turn_no), 0), COUNT(CASE WHEN status = 'streaming' THEN 1 END)
             FROM conversation_turns WHERE project_id = ?1 AND conversation_id = ?2",
            params![project_id, conversation_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if running > 0 {
            return Err(StorageError::Conversation("reply_in_progress"));
        }
        if last + 2 > MAX_TURNS_PER_CONVERSATION {
            return Err(StorageError::Conversation("conversation_full"));
        }
        if remember_model {
            tx.execute(
                "UPDATE conversations SET model = ?3
                 WHERE project_id = ?1 AND conversation_id = ?2",
                params![project_id, conversation_id, model],
            )?;
        }
        let mut turns = Vec::with_capacity(2);
        for (turn_no, role, content, status) in [
            (last + 1, "user", text, "complete"),
            (last + 2, "assistant", "", "streaming"),
        ] {
            let assistant = role == "assistant";
            tx.execute(
                "INSERT INTO conversation_turns (project_id, conversation_id, turn_no, role,
                     content, status, model_id, model_version, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                params![
                    project_id,
                    conversation_id,
                    turn_no,
                    role,
                    content,
                    status,
                    assistant.then_some(model),
                    assistant.then_some(model_version),
                    now
                ],
            )?;
            let turn = load_turn(&tx, project_id, conversation_id, turn_no)?;
            append_event(
                &tx,
                project_id,
                conversation_id,
                turn_no,
                "turn",
                &json!(turn),
                now,
            )?;
            turns.push(turn);
        }
        tx.commit()?;
        let assistant = turns.remove(1);
        Ok((turns.remove(0), assistant))
    }

    /// Appends reply text. `Ok(false)`, writing nothing, when the turn no
    /// longer streams (cancelled or ended elsewhere).
    pub fn append_reply_delta(
        &mut self,
        project_id: &str,
        conversation_id: &str,
        turn_no: i64,
        text: &str,
        now: i64,
    ) -> Result<bool, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let updated = tx.execute(
            "UPDATE conversation_turns SET content = content || ?4, updated_at = ?5
             WHERE project_id = ?1 AND conversation_id = ?2 AND turn_no = ?3
                 AND status = 'streaming'",
            params![project_id, conversation_id, turn_no, text, now],
        )?;
        if updated == 0 {
            return Ok(false);
        }
        append_event(
            &tx,
            project_id,
            conversation_id,
            turn_no,
            "delta",
            &json!({ "text": text }),
            now,
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Ends the conversation's streaming turn `turn_no`; `None` when it does
    /// not stream. The first end wins.
    pub fn finish_turn(
        &mut self,
        project_id: &str,
        conversation_id: &str,
        turn_no: i64,
        end: TurnEnd<'_>,
        now: i64,
    ) -> Result<Option<Turn>, StorageError> {
        let stop_wins = end.proposal.is_some();
        self.end_turn(project_id, conversation_id, turn_no, end, stop_wins, now)
    }

    /// [`Database::finish_turn`] for a turn whose tool call was refused: an
    /// active emergency stop wins over that outcome.
    pub fn finish_turn_refusing_call(
        &mut self,
        project_id: &str,
        conversation_id: &str,
        turn_no: i64,
        end: TurnEnd<'_>,
        now: i64,
    ) -> Result<Option<Turn>, StorageError> {
        self.end_turn(project_id, conversation_id, turn_no, end, true, now)
    }

    fn end_turn(
        &mut self,
        project_id: &str,
        conversation_id: &str,
        turn_no: i64,
        mut end: TurnEnd<'_>,
        stop_wins: bool,
        now: i64,
    ) -> Result<Option<Turn>, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // The caller's stop check is throttled: a stop it has not seen yet
        // must not leave a proposal that is startable after release.
        if stop_wins && require_emergency_not_active(&tx).is_err() {
            end.status = "cancelled";
            end.reason = Some("emergency_stop_active");
            end.proposal = None;
        }
        let turn = finish_turn_tx(&tx, project_id, conversation_id, turn_no, &end, now)?;
        if turn.is_some() {
            tx.commit()?;
        }
        Ok(turn)
    }

    /// Ends the streaming turn and submits the goal task its tool call asked
    /// for, with the conversation link, in one transaction. Refused, writing
    /// nothing, while the emergency stop is active, when the turn no longer
    /// streams, and at the task limit.
    #[allow(clippy::too_many_arguments)]
    pub fn finish_turn_with_task(
        &mut self,
        project_id: &str,
        conversation_id: &str,
        turn_no: i64,
        end: TurnEnd<'_>,
        task_id: &str,
        goal: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<(), StorageError> {
        self.submit_goal_task(project_id, task_id, goal, clock, redactor, |tx, now| {
            require_emergency_not_active(tx)?;
            finish_turn_tx(tx, project_id, conversation_id, turn_no, &end, now)?
                .ok_or(StorageError::Conversation("no_reply_running"))?;
            link_task_tx(tx, project_id, conversation_id, task_id, now)
        })?;
        Ok(())
    }

    /// The turn number of the reply running in this conversation.
    pub fn streaming_turn(
        &self,
        project_id: &str,
        conversation_id: &str,
    ) -> Result<Option<i64>, StorageError> {
        Ok(self
            .conn
            .query_row(
                "SELECT turn_no FROM conversation_turns
                 WHERE project_id = ?1 AND conversation_id = ?2 AND status = 'streaming'",
                params![project_id, conversation_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Ends every reply of the project that no process streams any more.
    pub fn interrupt_streaming_turns(
        &mut self,
        project_id: &str,
        now: i64,
    ) -> Result<(), StorageError> {
        let running: Vec<(String, i64)> = self
            .conn
            .prepare(
                "SELECT conversation_id, turn_no FROM conversation_turns
                 WHERE project_id = ?1 AND status = 'streaming'",
            )?
            .query_map([project_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for (conversation_id, turn_no) in running {
            let end = TurnEnd {
                status: "failed",
                reason: Some("interrupted"),
                ..TurnEnd::default()
            };
            self.finish_turn(project_id, &conversation_id, turn_no, end, now)?;
        }
        Ok(())
    }

    /// Events after `after_seq` in ascending order, one bounded page. `None`
    /// when `after_seq` is ahead of the conversation's log.
    pub fn conversation_events(
        &self,
        project_id: &str,
        conversation_id: &str,
        after_seq: i64,
    ) -> Result<Option<Vec<ConversationEvent>>, StorageError> {
        let latest: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM conversation_events
             WHERE project_id = ?1 AND conversation_id = ?2",
            params![project_id, conversation_id],
            |row| row.get(0),
        )?;
        if after_seq > latest {
            return Ok(None);
        }
        let mut statement = self.conn.prepare(
            "SELECT seq, turn_no, kind, payload FROM conversation_events
             WHERE project_id = ?1 AND conversation_id = ?2 AND seq > ?3
             ORDER BY seq LIMIT ?4",
        )?;
        let rows = statement.query_map(
            params![
                project_id,
                conversation_id,
                after_seq,
                CONVERSATION_EVENT_PAGE
            ],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )?;
        let mut events = Vec::new();
        for row in rows {
            let (seq, turn_no, kind, payload) = row?;
            let mut data: Value = serde_json::from_str(&payload)
                .map_err(|_| StorageError::Conversation("conversation_record"))?;
            // Turn events stored before schema 45 have no `proposal` key.
            if kind == "turn"
                && let Some(turn) = data.as_object_mut()
            {
                turn.entry("proposal").or_insert(Value::Null);
            }
            events.push(ConversationEvent {
                seq,
                turn_no,
                kind,
                data,
            });
        }
        Ok(Some(events))
    }
}
