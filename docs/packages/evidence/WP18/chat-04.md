# WP18 · Chat 04

[Previous](chat-03.md) · [Index](../../WP18-conversations.md) · [Results](records-02.md)

## H2 follow-up proposal — quota recheck and configured impact budget before dispatch

Recorded under the standing owner approval for beta H2, before implementation. Closes the H2 gap recorded in the [Phase 1 exit review](../../../work-plan/beta-chat-setup.md#phase-exit-review) and in the H2 limits ([chat-02](chat-02.md#h2-proposal--one-bound-read-through-the-task-dispatcher)): the quota gate runs at task creation only, and `serve` configures no impact budget, so neither is revalidated between task creation and provider dispatch.

### Gap analysis (at `b831a51`)

- `ChatService::start_task` and the bound-read turn call `Shared::admit_route` (`crates/impkeeper-orchestrator/src/chat.rs`) before `create_conversation_task` / `finish_turn_with_task`; nothing re-checks the stored route scope, the project preset or durable quota state when the serve loop later claims and runs the task (`crates/impkeeper-orchestrator/src/runner.rs`, `run_fresh`).
- The runner already admits `read_test_report` against a configured impact budget before its provider turn (`Orchestrator::admit_host_action`, `run_fresh`, ADR 0178), but the `serve` CLI passes no `PolicyEngine` (`Orchestrator::open`; ADR 0192 consequences), so a budget cannot be configured on this path.
- Existing coverage: quota exhausted at task creation, denial, stop, emergency stop, stale approval and restart at the approval wait (`crates/impkeeper-cli/tests/conversations.rs`).

### Objective

On the `serve` chat-created linked task path, revalidate the existing route/policy/quota gate after task creation and before provider dispatch, and let `serve` configure the existing host-policy impact budget so the already-present pre-provider budget admission applies to the linked task. Reuse `effective_route_requirements`, `overlay_candidates`, `evaluate_routes` and the existing impact-budget admission; no parallel mechanism, no bypass of the task dispatcher. Refusals leave zero task provider requests, zero tool effects and no confirmed journal entry.

### Non-goals

Other tools, model-chosen goals, failover or reply quota reservation, live provider calls, H4 rerun, H3 UI changes, UI or product API budget surfaces, new schema or product API changes, a Phase 1 exit.

### Contracts

[Conversation contracts](../../../contracts/conversation-contracts.md#model-tool-request-boundary) and [orchestrator contracts](../../../contracts/orchestrator-contracts.md#per-task-impact-budget), [runner service contracts](../../../contracts/runner-service-contracts.md) for the `serve` flag; ADR 0192 consequences and the H2 limits note. SQLite schema and product API contract unchanged unless a version literal sweep finds otherwise.

### Allowed files

`crates/impkeeper-orchestrator/src/{chat.rs,runner.rs,failover.rs}`, `crates/impkeeper-storage/src/conversations.rs`, `crates/impkeeper-cli/src/serve.rs`, `crates/impkeeper-cli/tests/conversations.rs` and the runner-contract version literals in existing test expectations, orchestrator tests, `docs/contracts/conversation-contracts.md`, `docs/contracts/orchestrator-contracts.md`, `docs/contracts/runner-contracts.md` and their changelog entries, `docs/adr/0209-wp18-linked-task-dispatch-revalidation.md` and the ADR index, `docs/packages/evidence/WP18/chat-04.md`, `docs/packages/evidence/WP18/records-02.md`, `docs/packages/WP18-conversations.md`, `docs/work-plan/beta-chat-setup.md`, `docs/work-plan/beta-release-ready.md`.

### Acceptance checks

Real loopback `serve` with the loopback fixture provider, focused tests in `crates/impkeeper-cli/tests/conversations.rs`: quota becoming exhausted after task creation (service stopped, snapshot recorded, restart) and while the task waits for the owner approval yields no further task provider request, no tool effect, no journal entry and no confirmed event; a configured exhausted impact budget parks the read task in the `budget` wait with one pending approval and yields zero task provider requests, zero tool effects and no confirmed journal entry; without a configured budget the positive path stays one linked task with one confirmed read and no duplicate dispatch; denial, stop, emergency stop, stale approval and restart cases stay green (reused or focused). Existing H1/H2/H3 tests stay green. Format, clippy `-D warnings`, the conversations target, repository gates and PR CI pass. The `serve` flag is validated before the database opens and refuses an invalid or out-of-range budget with a fixed label.

### Budget

One implementation session; fixtures only, no live provider calls, no paid services.
