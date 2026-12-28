# A reply may propose a task; only the owner starts it

Status: accepted (2026-12-28), [WP18](../packages/WP18-conversations.md) slice 5a, accepted with fixture evidence (CI 52235184374).

A reply request offers one tool, `propose_task(goal)`. A model call has no authority: it is stored with its assistant turn (schema 45) and shown to the owner, who starts it with the existing `POST /{id}/tasks`. There is no second execution path, so gates, approvals, budgets and the emergency stop apply unchanged. Rules are in the [conversation contracts](../contracts/conversation-contracts.md#proposals).

Letting the model start tasks, even behind an approval, would turn text from a conversation (including pasted external content) into a task without an owner decision and needs its own authority rule. A proposal needs none.

No tool result is returned to the model. A second provider call per proposal would add cost, a tool-history path and a way for task content to leave with the next request. The trade-off: the model cannot react to the proposal and does not learn whether it was started.

The proposal is a field of the turn, at most one per reply, not a list or a record type of its own. It is replayed by the existing `turn` events and bounded by the turn limit. It is stored only when the reply completes, so a cancelled or failed reply leaves nothing to start.

The start request names the proposal optionally and keeps its own `goal`: the owner may edit it, and marking happens once, in the task's transaction.
