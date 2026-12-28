# ADR 0189: tasks and approvals in the chat window

Status: accepted (standing owner approval), accepted with fixture evidence (CI 52199299506).

## Context

The chat window has to start tasks and decide approvals over the [contract of slice 4a](../contracts/conversation-contracts.md#tasks). A lost answer to a task start must not produce a second task.

## Decision

- Starting a task is a separate, confirmed action, never a way of sending a message.
- The client creates the task id and reuses it for the same conversation and goal until the task is known to exist. It never repeats the write by itself; it reads the conversation instead.
- The approval card and confirmation are one component shared with the approval inbox, and both use the existing decision route.
- Task entries are current state: a stream frame replaces the entry of its task.

## Consequences

- The id is held in memory only. After a reload the conversation's task list is the evidence.
- The owner reads generated ids, not chosen ones.
- A frame read just before a decision can show the decided approval again for one stream interval; a second decision is refused by the service.
