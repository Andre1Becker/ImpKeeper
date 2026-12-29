# WP18 · Chat 02

[Previous](chat-01.md) · [Index](../../WP18-conversations.md) · [Next](chat-03.md)

## Slice 5b proposal — task proposals in the chat window

Recorded before implementation under the standing owner approval.

**Objective.** The live chat shows a proposal with its assistant turn, live from the stream and after a reload, as not started or started. The goal is plain text, labelled as a suggestion by the model that has not run. The owner starts it through the slice 4b start-task form and confirmation; the request names the proposal (`proposal_turn_no`). A reply that holds only a proposal does not look empty.

**Non-goals.** Any Rust, schema or product API change, editing or dismissing proposals, other tools, model capability checks.

**Contracts.** [Conversation contracts](../../../contracts/conversation-contracts.md#proposals), unchanged. UI contract 52: [tasks in chat](../../../contracts/interface-live-contracts.md#tasks-and-approvals-in-chat). One request per confirmation; an unknown outcome is read back, never resent.

**Allowed files.** `ui/` (design system, web app, tests, flake policy, `README.md`); interface contract docs, this brief, roadmap and indexes; an ADR only if a trade-off arises.

**Acceptance checks.** Focused unit tests in `live-chat.test.tsx` and an e2e case in `chat.spec.ts`: a proposal appears from the stream and from the detail; nothing is sent before confirmation; the request names the proposal once; the started state is shown; refusals are readable and keep the goal; keyboard and phone width work. Format, lint, typecheck, unit and end-to-end tests pass.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

## Slice 5c proposal — confirmed task results in the chat window

Recorded before implementation under the standing owner approval.

**Objective.** A task entry gets one nullable key `result` = `{test, file, line}`, read from the existing confirmed receipt with the validation, size bound and fail-closed redaction of the contract-17 result route (shared code). A missing, unconfirmed or unsupported receipt is `null` and never fails the conversation read or stream. The chat window shows it as plain text, labelled as the confirmed result of the bound report read, not a model answer, live and after reload.

**Non-goals.** Persisting the model answer, sending results to the model, new routes, tools or task types, schema or runner contract changes.

**Contracts.** [Conversation contracts](../../../contracts/conversation-contracts.md#confirmed-result). Product API contract 23, UI contract 53, SQLite schema 45 unchanged. No ADR: no trade-off beyond [ADR 0169](../../../adr/0169-wp13-live-confirmed-tool-result.md).

**Allowed files.** `crates/impkeeper-security`, `-storage` (one read query), `-orchestrator`, `-cli` tests; version expectations in existing tests, `scripts/mvp/` and `ui/`; `ui/` strict chat parser and result line; contract docs and this brief.

**Acceptance checks.** A real `serve` with a loopback provider: `result` is `null` before completion and shown in the detail after completion and restart. One unit test in `live-chat.test.tsx`, one e2e case in `chat.spec.ts`. Format, clippy, lint, typecheck, unit and end-to-end tests pass.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

## Slice 5d proposal — confirmed task results in the chat history

Recorded before implementation under the standing owner approval.

**Objective.** A reply request carries the confirmed result of the completed tasks of its conversation, so a follow-up question can use it. The result is read by the code behind the task entry's `result` key (same validation, size bound and redaction) at send time.

**Non-goals.** Storing the task's model answer or a copy of the result, sending goals, progress or other task content, new tools, routes or task types, schema or UI changes.

**Contracts.** [Conversation contracts](../../../contracts/conversation-contracts.md#results-in-the-history). The results form one labelled block of untrusted data at the end of the single system message, so no message is added in any wire family and nothing appears as the owner's or the model's words ([ADR 0191](../../../adr/0191-wp18-results-in-history.md)). The block counts toward the history byte bound. Product API contract 23, UI contract 53 and SQLite schema 45 unchanged: no record or response shape changes.

**Exposure finding.** A completed task's run already sent these three values to a provider as the result of its tool call. The reply goes to the service's own route, account and credential reference, which the task runs use, after the reply's preset, route policy, consent and emergency-stop checks. A result is additionally left out unless the reply's route also passes the gates with the task's id as task scope, so the block does not widen a task-scoped route policy (an earlier reply that repeated the values is a stored turn and is resent as history regardless). No permission or data class is added. Three differences remain: the reply model may be another `--chat-model` of the same route (with its own consent check), a task that ran on a failover route may have sent the values only there, and a service restarted with another provider configuration sends older results to a provider that never received them (reply and task gates still apply).

**Allowed files.** `crates/impkeeper-orchestrator/src/chat.rs`, `crates/impkeeper-cli/tests/conversations.rs`, the conversation contracts, ADR 0191 with its index row, and this brief.

**Acceptance checks.** Real `serve`, loopback provider: the follow-up request holds no result before confirmation; it holds the confirmed result after completion and after a restart; another conversation's request does not; an unsupported receipt is left out and the reply completes. Format, clippy with `-D warnings`, the conversations target and CI pass.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

## H1a proposal — chat tool request boundary

Recorded under standing owner approval for [beta H1](../../../work-plan/beta-chat-setup.md). Prerequisite: accepted slice 5d. Applies Round 33 Q351–Q353; WP04 owns execution tools, not chat proposals.

**Objective.** Define the difference between a model tool request and an owner-started task proposal. Specify host-bound project and resource scope for a future model-requested read, and verify that the current chat path fails closed.

**Non-goals.** Advertising or dispatching a direct read (H2), changing production code, exposing a new refusal in the product API, changing schema, calling live providers or closing WP18.

**Allowed files and tools.** This brief, `docs/contracts/conversation-contracts.md`, `crates/impkeeper-cli/tests/conversations.rs`; Git, Cargo, local loopback fixtures, independent review and repository CI. No external provider use; USD 0; one session, up to 45 minutes and 30,000 agent tokens.

**Acceptance checks.** A real `serve` offers only `propose_task`; a valid proposal is stored with no task or tool effect before the owner explicitly starts it. Unsupported calls, malformed JSON, and calls attempting to set project or resource scope do not become proposals or dispatch work. A well-formed unsolicited bound read is unavailable too. Assert no task or confirmed tool effect before the owner action. Run the focused fixture and docs-link check; record independent review and CI before acceptance.

**Coverage and limits.** The fixture shows that no task, approval, journal entry or confirmed effect exists before the owner starts a task. It cannot observe a direct file read that records nothing; that the chat path has none rests on code inspection (a tool call only feeds `proposed_goal`). Refusal of unavailable or mismatched report bindings is specified in the contract but not exercised; it belongs to H2, which stays open, and H1a does not close WP18.

## H2 proposal — one bound read through the task dispatcher

Recorded under the standing owner approval for [beta H2](../../../work-plan/beta-chat-setup.md). Prerequisites: accepted slices 5a–5d and H1a.

**Objective.** A chat reply may request exactly one direct read, `read_test_report` with an empty object as arguments. The service turns it into an ordinary linked goal task with a service-written goal, so the existing dispatch path (route and policy gates, approval including `serve --ask-read`, emergency stop, lease, journal, confirmed effect) applies. A refused, denied, stopped or stale-approval request yields zero tool effects, and so does one whose route quota is exhausted when the task is created.

**Non-goals.** UI work (H3), any other tool, a tool result sent back to the model, model-chosen goals for a started task, new routes or decision routes, failover or quota reservation for replies, closing WP18, live provider calls.

**Contracts.** [Conversation contracts](../../../contracts/conversation-contracts.md#model-tool-request-boundary), [ADR 0192](../../../adr/0192-wp18-model-requested-read.md). SQLite schema 46 and product API contract 24 unchanged: the existing task link and task entry carry the result.

**Allowed files.** `crates/impkeeper-orchestrator/src/chat.rs`, `crates/impkeeper-storage/src/conversations.rs` and `db.rs`, `crates/impkeeper-cli/src/serve.rs` and `tests/conversations.rs`; the conversation contracts, ADR 0192 with its index row, this brief, the package index and the roadmap.

**Acceptance checks.** A real `serve` with a loopback provider: one call creates one linked task whose read is confirmed once without `--ask-read`; with `--ask-read` nothing happens before the owner approves. Denial, emergency stop or cancel during the reply, emergency stop before dispatch, an exhausted route quota, a task-scope policy refusal and a stale approval leave no confirmed effect and no journal row; denial, the stop before dispatch and the stale approval also after a restart. Bad, nonempty or extra arguments, other tool names, a second call and an unavailable or mismatched report binding create no task, no proposal and no effect. Existing tests stay green. `cargo fmt --all --check`, the conversations target and clippy with `-D warnings` pass.

**Limits.** `serve` configures no impact budget and nothing re-checks the quota between task creation and the run, so "exhausted budget yields zero effects" holds for the quota stage at task creation only. The 32-task limit is not exercised by a test for this path (neither the withheld offer nor the refusal at turn end). A store failure is exercised at the task link only, not in the route check.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.
