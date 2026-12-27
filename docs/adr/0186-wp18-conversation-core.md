# Conversations call the provider beside the task runner

Status: proposed (2026-12-27), [WP18](../packages/WP18-conversations.md) slice 2, implemented; review findings fixed, not re-reviewed.

A reply is not a task. The write-capable service runs it on its own thread with its own database connection, through the runner's provider client, credential source, consent gate and stored route policy. It creates no task, lease or checkpoint. Records, events and gates are in the [conversation contracts](../contracts/conversation-contracts.md).

The alternative, one task per reply, would reuse quota, cost evidence and recovery, but the queue runs one task at a time behind tool approval and report completion, so chat would wait for tasks and could not stream. The trade-off: failover, quota reservation and cost evidence do not apply to replies yet, and tools in chat (slice 4) must start tasks rather than run inside a reply.

Turns and an append-only event log are written together; streams poll the log, so a reload and a restart use the same replay path. The log is not pruned.

Streamed text is forwarded before the broker sanitizes the complete response, so the provider client redacts it itself with the call's credential, holding back a tail that could start a secret. Only this text is stored.

`serve` still binds one project by flags. It reads the registry only to find that project's profile and preset for conversations.
