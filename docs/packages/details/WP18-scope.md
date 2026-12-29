# Scope and budget

[WP18-conversations](../WP18-conversations.md)

## Objective and non-goals

Make chat the central surface for working in a project with its agent profile ([Round 33](../../round-33-decisions.md), Q351–Q355).

Not in this package: attachments, branching and voice (Q354), conversations without a project (Q352), agent profile templates (Q307) and the full first-run wizard, which stays with WP01 (Q298) and follows this package.

## Scope

Planned slices, in order. Each needs its own proposal with allowed files, contracts and budget before implementation.

1. **Projects and agent profiles, lean.** Create, list and select, through the Round 25 contract (Q296, Q303) and in the UI. Only the fields chat needs; unset values take the Round 25 defaults.
2. **Conversation core.** Persistent conversations per project, stored turns, streamed replies, model choice and cancel, over the product API. Text only, no tools.
3. **Chat window.** Conversation list, history and composer in the live UI.
4. **Tools and tasks in chat.** Tool actions and started tasks with their progress and approvals in the history (Q351, Q353).

Contracts to agree before parallel work: project and profile records, conversation and turn records, stream events and their replay cursor.

## Budget

Agreed per slice before execution.
