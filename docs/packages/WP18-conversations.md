# WP18 — Conversations (chat)

- Status: planned — brief drafted; no slice proposed or implemented
- Dependencies: WP01 setup and `project new`/`profile new` contract ([Round 25](../round-25-decisions.md)); WP02 policy, approvals and audit; WP03 provider routes; WP04 runtime and tools; WP05 orchestrator; WP12 shell; WP13 product API and event stream
- Reviewer: independent review per slice; owner acceptance under the standing approval

## Objective and non-goals

Make chat the central surface for working in a project with its agent profile ([Round 33](../round-33-decisions.md), Q351–Q355).

Not in this package: attachments, branching and voice (Q354), conversations without a project (Q352), agent profile templates (Q307) and the full first-run wizard, which stays with WP01 (Q298) and follows this package.

## Scope

Planned slices, in order. Each needs its own proposal with allowed files, contracts and budget before implementation.

1. **Projects and agent profiles, lean.** Create, list and select, through the Round 25 contract (Q296, Q303) and in the UI. Only the fields chat needs; unset values take the Round 25 defaults.
2. **Conversation core.** Persistent conversations per project, stored turns, streamed replies, model choice and cancel, over the product API. Text only, no tools.
3. **Chat window.** Conversation list, history and composer in the live UI.
4. **Tools and tasks in chat.** Tool actions and started tasks with their progress and approvals in the history (Q351, Q353).

Contracts to agree before parallel work: project and profile records, conversation and turn records, stream events and their replay cursor.

## Acceptance tests

- A conversation and its history survive a browser reload and a service restart, and belong to exactly one project.
- A follow-up reply uses the earlier turns; cancel stops a running reply without losing stored history.
- A tool action from chat passes the same policy, approval, budget and emergency-stop checks as a task.
- Chat adds no permission beyond those of the project.
- Fixture evidence and live evidence are recorded separately; no live call happens without its own authorization.

## Budget

Agreed per slice before execution.

## Slice history

None.

## Result

None.
