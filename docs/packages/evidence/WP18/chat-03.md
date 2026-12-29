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

## H3 follow-up proposal — a denial visible after a page reload

Accepted on 2026-12-29 under the standing owner approval for beta [H3](../../../work-plan/beta-chat-setup.md): implementation `9dabf5b`, CI run 52491469955 (jobs commit-policy, checks, ui and desktop passed); see the [result](#h3-follow-up-result). Prerequisites: the accepted H3 slice above.

**Gap analysis** (at `38df195`).

- The task entry carries pending approvals only: `crates/impkeeper-orchestrator/src/chat.rs:405-441` reads `list_pending` and filters by task; `crates/impkeeper-security/src/product_api.rs:2634-2640` and `approvals.rs:727-734` keep `Pending` records only. A decided record is not in any conversation response.
- The decision is already stored: `approvals.rs:792-813` records `Denied` in the durable approval store (`crates/impkeeper-storage/src/approvals.rs:823` lists every record). No new record or schema is needed.
- The chat keeps a confirmed decision in memory only (`ui/packages/design-system/src/components/LiveChat.tsx:165`, cleared at `:202`), and for a waiting task without a pending approval says the service does not report why (`:693-697`). The strict parser has no key for a decision (`ui/packages/design-system/src/live-chat.ts:138-147`).

**Objective.** Add the nullable key `latest_approval` (`{"approval_id", "status"}`) to the conversation task entry (detail, task start response, `conversation_task` events), read from the approval store in the same snapshot as the pending list, and show a decided status at the task after a reload. A denial is claimed only when the newest record of the task says `denied`.

**Non-goals.** A new decision or task route, task controls in chat, the decision reason, actor or time, model answers, Markdown or HTML rendering, a schema change, closing WP18, the H4 live trace.

**Contracts.** [Conversation tasks](../../../contracts/conversation-contracts.md#tasks); product API contract 26 to 27; [tasks and approvals in chat](../../../contracts/interface-live-contracts.md#tasks-and-approvals-in-chat); UI contract 58 to 59. SQLite schema 49 unchanged. No ADR: an additive key over the existing single record, no trade-off.

**Allowed files.** `crates/impkeeper-security/src/{product_api.rs,approvals.rs,lib.rs}`, `crates/impkeeper-orchestrator/src/chat.rs`, `crates/impkeeper-cli/tests/conversations.rs`, `LiveChat.tsx`, `live-chat.ts`, their unit and end-to-end tests, the product API and UI contract version literals (tests, fixtures, mirrors, `scripts/mvp/`), the contracts and changelog named above, this brief and the beta index.

**Acceptance checks.** Fixtures only. The entry carries the newest record of its own project and task with the exact two keys, for each stored status, `null` without one, and no scope text; a denial is still there after a service restart; unit and end-to-end tests: a denial shows after a fresh load, a pending approval keeps its decide controls and claims no denial, a waiting task without a record claims none; the parser refuses a missing or malformed key; existing H3 tests pass. Version-literal sweep and one full workspace test run.

**Limits kept.** `status` is the stored state, not current authority: an `approved` record older than an emergency stop can no longer be used, and a `pending` record past its expiry stays `pending` until something acts on it. A withdrawn and a materially changed record both read `invalidated`. The store's timeout resolution also records `denied` (`approvals.rs:856-867`); no production caller uses it today.

**Budget.** One implementation session (cap 4 agent-hours); fixtures only, no live provider calls, no paid services.

### H3 follow-up result

**Built.** Conversation task entries carry the nullable `latest_approval` (`{"approval_id", "status"}`) and the chat shows a decided status at the task after a reload. Product API contract 27, UI contract 59; no schema change, no ADR. Fixtures only.

**Review.** The first independent review blocked: F1 (important, the de-duplication assertion in `ui/apps/web/tests/live-chat.test.tsx` was vacuous) and F2 (minor, stale schema number in the conversation contracts). Both are fixed in `9dabf5b`; a focused re-review of `a20e3c3..9dabf5b` approved with no remaining findings.

**Local checks.** Passed:

- `cargo test --locked --workspace --no-fail-fast`: 1826 passed, 0 failed. This run predates the final test edits; only the touched targets were rerun afterwards.
- `cargo test --locked -p impkeeper-cli --test conversations`: 13; `cargo test --locked -p impkeeper-security --lib task_approvals`: 1; `docs_links`: 1.
- Vitest `live-chat.test.tsx`: 32; Playwright `chat.spec.ts` and `live-workspace.spec.ts`: 38.
- `cargo clippy --locked --workspace --all-targets -- -D warnings` (cached rerun), `cargo fmt --all --check` and `git diff --check`: clean.

**CI on `9dabf5b`.** UI unit tests 574 passed; Playwright and accessibility checks 120 passed.

**Limits and open items.**

- The newest approval record wins: a later approval of another kind replaces an earlier read denial. The line states the latest approval of the task, not of the read.
- The status is stored state, not authority: `approved` may be unusable after an emergency stop and `pending` may be past expiry.
- Withdrawn and materially changed records both read `invalidated`; a timeout resolution reads `denied`.
- The new fixtures are in `product_api.rs` and `conversations.rs`, not in `remote.rs`.
- The H4 owner-run live trace remains open.
