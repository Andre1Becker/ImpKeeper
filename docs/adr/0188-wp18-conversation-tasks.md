# Tasks from a conversation are ordinary tasks with a link

Status: accepted (2026-12-28), [WP18](../packages/WP18-conversations.md) slice 4a, accepted with fixture evidence (CI 52194390241).

The owner starts a task from a conversation; the chat service calls the one goal submission of the task submit route and writes a link row (schema 44) in the same transaction. There is no second execution path: claim, policy, approval, budget, emergency stop and runner are those of any task, and approval decisions use the existing route. Rules and shapes are in the [conversation contracts](../contracts/conversation-contracts.md#tasks).

The start applies the project's route gates of a reply before the write, because the task submit route and the runner do not read the registry preset; without this a `local_only` project could send a task's goal to an external route from its conversation. The check is at start only, for the service's default model. Closing the gap for the plain task route and the runner stays open.

The history does not copy task content. Status, goal, progress and pending approvals are read from their records when the conversation is read, and the stream sends an entry again when it changes, without a cursor. The alternative, writing task changes into the conversation event log, needs every task writer to know about conversations or a follower that can miss changes. The trade-off: the stream shows current state, not the steps between two checks, and polls per open conversation.

The goal, progress and approvals are returned by owner-only conversation routes, which already carry the owner's text; the task routes keep not returning the goal.

Model-initiated task starts are not offered. They need a tool in the reply request and a rule for the authority of a model request; a reply still sends no tools.
