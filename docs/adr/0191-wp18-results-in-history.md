# Confirmed task results reach the chat model as data in the system message

Status: accepted (2026-12-28, standing owner approval), [WP18](../packages/WP18-conversations.md) slice 5d.

A follow-up question needs what a chat task found. The reply request appends the confirmed report citations of the conversation's tasks to its system message, labelled as untrusted tool data. Rules are in the [conversation contracts](../contracts/conversation-contracts.md#results-in-the-history).

The other shapes were rejected. A `user` message would read as the owner's words and an `assistant` message as a model answer, and either can break role alternation. A replayed tool call and `tool` result would claim a call the reply model never made, and reply history carries no tool exchange in every wire family.

The trade-off: the system message is the most trusted position, and receipt strings come from a file. They are limited to the citation fields (names of at most 160 characters from a narrow character set without spaces, and a line number), pass the redactor and are labelled as data. A label is not an enforcement boundary; a reply still has no authority beyond [proposing](0190-wp18-task-proposals.md) a task. Sending any free-text task content this way would need a new decision.

This changes one consequence noted in [ADR 0190](0190-wp18-task-proposals.md): task content now leaves with a later reply request. The proposal call itself still returns nothing.
