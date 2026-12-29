# WP18 · Chat 03

[Previous](chat-02.md) · [Index](../../WP18-conversations.md) · [Next](records-01.md)

## H3 proposal — approval, denial and result in the chat history

Recorded under the standing owner approval for [beta H3](../../../work-plan/beta-chat-setup.md). Prerequisites: accepted slices 4b, 5b, 5c and H2.

**Already in place.** Pending approvals with decide controls in the task card, the confirmed result from the stream and the detail response, stream reconnect, one request per write with read-back instead of resend, and a bounded, redacted, plain-text result (slices 3, 4b, 5b, 5c).

**Objective.** Close the UI gaps only: a decision the owner takes in the chat stays visible at its task until the conversation is left or the page reloads; a task that waits for an approval while none is pending says so; a failed history read is shown as unavailable, and marks already shown history as possibly out of date, with a read-only retry; task goal, progress and next step are length-bounded.

**Non-goals.** Any Rust, schema or product API change, a new decision or task route, task controls in chat, model answers, Markdown or HTML rendering, closing WP18, live provider calls.

**Not covered: denial after a reload.** The task entry carries only pending approvals, and a denied read leaves the task waiting with wait reason `approval`, which an expired, withdrawn or just granted approval also shows. Naming the denial after a reload needs a product API change (the entry would carry the decision). That change is not part of this slice, so this part of beta H3 stays open.

**Contracts.** [Tasks and approvals in chat](../../../contracts/interface-live-contracts.md#tasks-and-approvals-in-chat) and [live chat](../../../contracts/interface-live-contracts.md#live-chat); UI contract 54 to 55. SQLite schema 46 and product API contract 24 unchanged. No ADR: no architectural trade-off.

**Allowed files.** `ui/packages/design-system/src/components/LiveChat.tsx`, `ui/apps/web/tests/live-chat.test.tsx`, `ui/apps/web/e2e/chat.spec.ts`, the UI contract version literals (`src/events.ts`, `tests/events.test.ts`, `tests/model-quota.test.tsx`), the interface contracts and their changelog, this brief, the package index and the roadmap.

**Acceptance checks.** Unit and end-to-end tests with fixtures: a pending approval and a denial are visible at the task; a waiting task without a pending approval does not claim a denial; the confirmed result shows live and after a reload; reload, a closed confirmation and a cancel with an unknown outcome send no further write; a failed history read shows the unavailable state and its retry only reads; long or markup-like values are bounded or refused and never rendered as markup. Keyboard and phone width for the retry. Prettier, lint, typecheck, unit and end-to-end tests pass.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.
