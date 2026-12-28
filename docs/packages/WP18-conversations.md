# WP18 — Conversations (chat)

- Status: in progress — slice 1 (projects and agent profiles) accepted with fixture evidence (CI 52168292320); slice 2 (conversation core) accepted with fixture evidence (CI 52177616022); slice 3 (chat window) accepted with fixture evidence (CI 52185801553); slice 4a (tasks from chat, backend) accepted with fixture evidence (CI 52194390241); slice 4b (tasks and approvals in chat) accepted with fixture evidence (CI 52199299506); model-initiated tools still open; slice 5a (task proposals, backend) accepted with fixture evidence (CI 52235184374); slice 5b (proposals in the chat window) accepted with fixture evidence (CI 52239385461); slice 5c (confirmed task results in chat) accepted with fixture evidence (CI 52243571974); slice 5d (confirmed results in the chat history) accepted with fixture evidence (CI 52252601860); one owner-run live chat run passed (2026-12-28); H1a (chat tool request boundary) accepted with fixture evidence (CI 52339855428); H2 (bound read through the task dispatcher) accepted with fixture evidence (CI 52351934815); H3 (approval, denial and confirmed result in the chat history) accepted with fixture evidence (CI 52360616517)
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

## Slice 1 proposal — lean projects and agent profiles

Recorded before implementation under the standing owner approval.

**Objective.** Create, list and select projects and agent profiles through the CLI, the product API and the live UI.

**Non-goals.** Conversations, agent profile templates (Q307), setup record and first-run wizard, interactive TTY wizard, editing or deleting records, security or autonomy overrides, enforcement of the stored preset, autonomy level, data class or preferred model, budgets, knowledge indexing, serving more than one project per service.

**Contracts.** New [registry contracts](../contracts/registry-contracts.md): records, validation, defaults, manifest version 1 and routes. SQLite schema 42 (additive; `tasks.project_id` gets no foreign key, so existing ids stay valid). Product API contract 19.

**Allowed files.** `migrations/0042_*`; `crates/impkeeper-storage`, `crates/impkeeper-core` (schema version), `crates/impkeeper-security` (`product_api.rs`, `remote.rs`), `crates/impkeeper-cli` (command, tests, schema-version expectations); `Cargo.toml`/`Cargo.lock` (`toml` parser); `ui/packages/design-system`, `ui/apps/web`; contract docs, ADR, this brief, roadmap and indexes. Added during implementation: schema and contract version expectations in existing tests of all crates and in `scripts/mvp/`.

**Budget.** One implementation session; no live provider calls, no paid services.

**Stated, open deviation from Q303.** Q303 refuses `project new`/`profile new` before setup activation. No setup record exists yet and Q355 orders this slice before the wizard, so the commands run without that check. It stays open until WP01 delivers the setup record. Update: WP01 setup slice 6 adds the refusal while a started setup is not activated; installations without a setup record stay unrestricted ([WP01](WP01-foundation.md)).

## Slice 2 proposal — conversation core

Recorded before implementation under the standing owner approval.

**Objective.** Persistent conversations per registry project with stored turns, streamed assistant replies, model choice and cancel over the product API. The project's agent profile supplies persona and preferred model.

**Non-goals.** Tools, tasks or approvals in chat (slice 4), chat UI (slice 3), attachments, branching, voice, a CLI surface, renaming or deleting conversations, failover between routes, quota reservations and cost evidence for chat, serving more than one project per service.

**Contracts.** New [conversation contracts](../contracts/conversation-contracts.md): conversation and turn records, stream events, replay cursor, gates and limits. SQLite schema 43 (additive). Product API contract 20. [ADR 0186](../adr/0186-wp18-conversation-core.md).

**Allowed files.** `migrations/0043_*`; `crates/impkeeper-storage`, `crates/impkeeper-core` (schema version, streaming redaction), `crates/impkeeper-providers` (incremental text callback), `crates/impkeeper-orchestrator` (chat service), `crates/impkeeper-security` (`product_api.rs`, `remote.rs`), `crates/impkeeper-cli` (`serve`, tests, version expectations); version expectations in existing tests, `scripts/mvp/` and `ui/`; contract docs, ADR, this brief and indexes.

**Budget.** One implementation session; fixture providers only, no live provider calls, no paid services.

## Slice 3 proposal — chat window

Recorded before implementation under the standing owner approval.

**Objective.** In the live view (`?live=1`) the owner can list and create conversations of the connected project, read their history, send a message with a chosen model, watch the reply stream in and cancel it. Chat is the first centre view when the service serves conversations; otherwise the task view stays first and chat states why it is unavailable.

**Non-goals.** Tools, tasks or approvals in chat (slice 4), Markdown or HTML rendering (replies are shown as plain text), attachments, branching, voice, renaming or deleting conversations, a chat in the fixture shell, any change to the product API, schema or Rust code.

**Contracts.** The [conversation contracts](../contracts/conversation-contracts.md), unchanged. The client parses responses strictly, ignores SSE comments, resubscribes with the last cursor and never resends a write whose outcome is unknown.

**Allowed files.** `ui/` (design system, web app, tests, flake policy, `README.md`); contract docs if the UI contract version moves, this brief, roadmap and indexes.

**Acceptance checks.** A reload shows the stored history; streamed text appears once, also after a reconnect; cancel keeps the partial reply; refusals are shown with a readable reason and keep the typed message; switching the project or ending the session drops chat data; the composer and list work by keyboard and at phone width.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

## Slice 4a proposal — tasks from a conversation (backend and contract)

Recorded before implementation under the standing owner approval. Scope item 4 is split: 4a is the backend and contract, 4b the UI.

**Objective.** The owner starts a task from a conversation over the product API. The task is submitted through the existing task submission path, so the runner, approvals, budgets and emergency stop treat it like any task. The conversation-to-task link is durable and project-scoped; history and stream show the task's status, progress and pending approvals, read from the existing records.

**Non-goals.** Model-initiated tool calls (carry-forward), tools inside a reply, rendering in the chat window (slice 4b), a new decision route, new tools or a new runner, sending task results to the model as chat history, linking existing tasks, a CLI surface.

**Contracts.** [Conversation contracts](../contracts/conversation-contracts.md) extended: `POST /{id}/tasks`, `tasks` in the detail response, `conversation_task` stream frames. SQLite schema 44 (additive link table). Product API contract 21. A new ADR.

**Allowed files.** `migrations/0044_*`; `crates/impkeeper-storage`, `crates/impkeeper-core` (schema version), `crates/impkeeper-orchestrator` (chat service), `crates/impkeeper-security` (`product_api.rs`, `remote.rs`), `crates/impkeeper-cli` (tests); version expectations in existing tests, `scripts/mvp/` and `ui/`; in `ui/` also the strict chat parsers so that the chat window accepts the new fields; contract docs, ADR, this brief and indexes.

**Acceptance checks.** A real `serve` with a loopback provider: start a task from a conversation, see it with progress and a pending approval, decide it on the existing route, restart the service and replay. Refused: foreign project or conversation, emergency stop, read-only service, a repeated task id (no duplicate).

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

## Slice 4b proposal — tasks and approvals in the chat window

Recorded before implementation under the standing owner approval.

**Objective.** In the live chat view the owner starts a task from the current conversation by an explicit, confirmed action separate from sending a message, sees the linked tasks in the history with status and progress, live and after a reload, and decides their pending approvals there through the existing decision route with the existing approval controls.

**Non-goals.** Model-initiated tool calls, any change to Rust code, schema or product API, a new decision route, the task's answer or tool results in chat, task controls (pause, stop, resume) in chat.

**Contracts.** [Conversation contracts](../contracts/conversation-contracts.md), unchanged: the client parses task entries and `conversation_task` frames strictly and never resends a write whose outcome is unknown.

**Allowed files.** `ui/` (design system, web app tests, flake policy, `README.md`); interface contract docs if the UI contract version moves, an ADR if a trade-off arises, this brief and indexes.

**Acceptance checks.** A started task appears linked with status and progress, updates from the stream and survives a reload; approving or denying needs a confirmation that names the scope hash and sends one request; refusals show readable text and keep the typed goal; an unknown outcome is not resent; the UI says that such a task can only read the bound test report; keyboard and phone width work.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

**Open point from slice 4a CI (no code here).** A service killed between creating an approval and parking the task leaves it `running` until the lease expires (about 60 s).

## Slice 5a proposal — a reply may propose a task (backend and contract)

Recorded before implementation under the standing owner approval. Model-initiated tools are split: 5a is the backend and contract, 5b the UI.

**Objective.** A reply request offers exactly one tool, `propose_task(goal)`. A call creates and starts nothing and grants nothing: it is stored as a proposal of that assistant turn, shown in conversation detail and in the stream. Only the owner starts it, through the existing `POST /{id}/tasks`, optionally naming the proposal so that it is marked started once.

**Non-goals.** Any other tool, a tool result sent back to the model, tasks started by a model, editing or dismissing proposals, rendering in the chat window (slice 5b).

**Contracts.** [Conversation contracts](../contracts/conversation-contracts.md#proposals). SQLite schema 45 (additive). Product API contract 22. [ADR 0190](../adr/0190-wp18-task-proposals.md).

**Allowed files.** `migrations/0045_*`; `crates/impkeeper-storage`, `-core` (schema version), `-providers`, `-orchestrator`, `-security`, `-cli`; version expectations in existing tests, `scripts/mvp/` and `ui/` (in `ui/` only strict chat parsers and versions, no rendering); contract docs, ADR, this brief and indexes.

**Acceptance checks.** A real `serve` with a loopback provider: a reply with a tool call yields a proposal in detail and stream; no task exists before the owner starts it; the start creates exactly one linked task; a restart keeps the proposal; a malformed call and a goal holding a secret create nothing; text-only replies are unchanged.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

## Slice 5b proposal — task proposals in the chat window

Recorded before implementation under the standing owner approval.

**Objective.** The live chat shows a proposal with its assistant turn, live from the stream and after a reload, as not started or started. The goal is plain text, labelled as a suggestion by the model that has not run. The owner starts it through the slice 4b start-task form and confirmation; the request names the proposal (`proposal_turn_no`). A reply that holds only a proposal does not look empty.

**Non-goals.** Any Rust, schema or product API change, editing or dismissing proposals, other tools, model capability checks.

**Contracts.** [Conversation contracts](../contracts/conversation-contracts.md#proposals), unchanged. UI contract 52: [tasks in chat](../contracts/interface-live-contracts.md#tasks-and-approvals-in-chat). One request per confirmation; an unknown outcome is read back, never resent.

**Allowed files.** `ui/` (design system, web app, tests, flake policy, `README.md`); interface contract docs, this brief, roadmap and indexes; an ADR only if a trade-off arises.

**Acceptance checks.** Focused unit tests in `live-chat.test.tsx` and an e2e case in `chat.spec.ts`: a proposal appears from the stream and from the detail; nothing is sent before confirmation; the request names the proposal once; the started state is shown; refusals are readable and keep the goal; keyboard and phone width work. Format, lint, typecheck, unit and end-to-end tests pass.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

## Slice 5c proposal — confirmed task results in the chat window

Recorded before implementation under the standing owner approval.

**Objective.** A task entry gets one nullable key `result` = `{test, file, line}`, read from the existing confirmed receipt with the validation, size bound and fail-closed redaction of the contract-17 result route (shared code). A missing, unconfirmed or unsupported receipt is `null` and never fails the conversation read or stream. The chat window shows it as plain text, labelled as the confirmed result of the bound report read, not a model answer, live and after reload.

**Non-goals.** Persisting the model answer, sending results to the model, new routes, tools or task types, schema or runner contract changes.

**Contracts.** [Conversation contracts](../contracts/conversation-contracts.md#confirmed-result). Product API contract 23, UI contract 53, SQLite schema 45 unchanged. No ADR: no trade-off beyond [ADR 0169](../adr/0169-wp13-live-confirmed-tool-result.md).

**Allowed files.** `crates/impkeeper-security`, `-storage` (one read query), `-orchestrator`, `-cli` tests; version expectations in existing tests, `scripts/mvp/` and `ui/`; `ui/` strict chat parser and result line; contract docs and this brief.

**Acceptance checks.** A real `serve` with a loopback provider: `result` is `null` before completion and shown in the detail after completion and restart. One unit test in `live-chat.test.tsx`, one e2e case in `chat.spec.ts`. Format, clippy, lint, typecheck, unit and end-to-end tests pass.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

## Slice 5d proposal — confirmed task results in the chat history

Recorded before implementation under the standing owner approval.

**Objective.** A reply request carries the confirmed result of the completed tasks of its conversation, so a follow-up question can use it. The result is read by the code behind the task entry's `result` key (same validation, size bound and redaction) at send time.

**Non-goals.** Storing the task's model answer or a copy of the result, sending goals, progress or other task content, new tools, routes or task types, schema or UI changes.

**Contracts.** [Conversation contracts](../contracts/conversation-contracts.md#results-in-the-history). The results form one labelled block of untrusted data at the end of the single system message, so no message is added in any wire family and nothing appears as the owner's or the model's words ([ADR 0191](../adr/0191-wp18-results-in-history.md)). The block counts toward the history byte bound. Product API contract 23, UI contract 53 and SQLite schema 45 unchanged: no record or response shape changes.

**Exposure finding.** A completed task's run already sent these three values to a provider as the result of its tool call. The reply goes to the service's own route, account and credential reference, which the task runs use, after the reply's preset, route policy, consent and emergency-stop checks. A result is additionally left out unless the reply's route also passes the gates with the task's id as task scope, so the block does not widen a task-scoped route policy (an earlier reply that repeated the values is a stored turn and is resent as history regardless). No permission or data class is added. Three differences remain: the reply model may be another `--chat-model` of the same route (with its own consent check), a task that ran on a failover route may have sent the values only there, and a service restarted with another provider configuration sends older results to a provider that never received them (reply and task gates still apply).

**Allowed files.** `crates/impkeeper-orchestrator/src/chat.rs`, `crates/impkeeper-cli/tests/conversations.rs`, the conversation contracts, ADR 0191 with its index row, and this brief.

**Acceptance checks.** Real `serve`, loopback provider: the follow-up request holds no result before confirmation; it holds the confirmed result after completion and after a restart; another conversation's request does not; an unsupported receipt is left out and the reply completes. Format, clippy with `-D warnings`, the conversations target and CI pass.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

## H1a proposal — chat tool request boundary

Recorded under standing owner approval for [beta H1](../work-plan/beta-release-ready.md#1-finish-chat-and-first-run). Prerequisite: accepted slice 5d. Applies Round 33 Q351–Q353; WP04 owns execution tools, not chat proposals.

**Objective.** Define the difference between a model tool request and an owner-started task proposal. Specify host-bound project and resource scope for a future model-requested read, and verify that the current chat path fails closed.

**Non-goals.** Advertising or dispatching a direct read (H2), changing production code, exposing a new refusal in the product API, changing schema, calling live providers or closing WP18.

**Allowed files and tools.** This brief, `docs/contracts/conversation-contracts.md`, `crates/impkeeper-cli/tests/conversations.rs`; Git, Cargo, local loopback fixtures, independent review and repository CI. No external provider use; USD 0; one session, up to 45 minutes and 30,000 agent tokens.

**Acceptance checks.** A real `serve` offers only `propose_task`; a valid proposal is stored with no task or tool effect before the owner explicitly starts it. Unsupported calls, malformed JSON, and calls attempting to set project or resource scope do not become proposals or dispatch work. A well-formed unsolicited bound read is unavailable too. Assert no task or confirmed tool effect before the owner action. Run the focused fixture and docs-link check; record independent review and CI before acceptance.

**Coverage and limits.** The fixture shows that no task, approval, journal entry or confirmed effect exists before the owner starts a task. It cannot observe a direct file read that records nothing; that the chat path has none rests on code inspection (a tool call only feeds `proposed_goal`). Refusal of unavailable or mismatched report bindings is specified in the contract but not exercised; it belongs to H2, which stays open, and H1a does not close WP18.

## H2 proposal — one bound read through the task dispatcher

Recorded under the standing owner approval for [beta H2](../work-plan/beta-release-ready.md#1-finish-chat-and-first-run). Prerequisites: accepted slices 5a–5d and H1a.

**Objective.** A chat reply may request exactly one direct read, `read_test_report` with an empty object as arguments. The service turns it into an ordinary linked goal task with a service-written goal, so the existing dispatch path (route and policy gates, approval including `serve --ask-read`, emergency stop, lease, journal, confirmed effect) applies. A refused, denied, stopped or stale-approval request yields zero tool effects, and so does one whose route quota is exhausted when the task is created.

**Non-goals.** UI work (H3), any other tool, a tool result sent back to the model, model-chosen goals for a started task, new routes or decision routes, failover or quota reservation for replies, closing WP18, live provider calls.

**Contracts.** [Conversation contracts](../contracts/conversation-contracts.md#model-tool-request-boundary), [ADR 0192](../adr/0192-wp18-model-requested-read.md). SQLite schema 46 and product API contract 24 unchanged: the existing task link and task entry carry the result.

**Allowed files.** `crates/impkeeper-orchestrator/src/chat.rs`, `crates/impkeeper-storage/src/conversations.rs` and `db.rs`, `crates/impkeeper-cli/src/serve.rs` and `tests/conversations.rs`; the conversation contracts, ADR 0192 with its index row, this brief, the package index and the roadmap.

**Acceptance checks.** A real `serve` with a loopback provider: one call creates one linked task whose read is confirmed once without `--ask-read`; with `--ask-read` nothing happens before the owner approves. Denial, emergency stop or cancel during the reply, emergency stop before dispatch, an exhausted route quota, a task-scope policy refusal and a stale approval leave no confirmed effect and no journal row; denial, the stop before dispatch and the stale approval also after a restart. Bad, nonempty or extra arguments, other tool names, a second call and an unavailable or mismatched report binding create no task, no proposal and no effect. Existing tests stay green. `cargo fmt --all --check`, the conversations target and clippy with `-D warnings` pass.

**Limits.** `serve` configures no impact budget and nothing re-checks the quota between task creation and the run, so "exhausted budget yields zero effects" holds for the quota stage at task creation only. The 32-task limit is not exercised by a test for this path (neither the withheld offer nor the refusal at turn end). A store failure is exercised at the task link only, not in the route check.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

## H3 proposal — approval, denial and result in the chat history

Recorded under the standing owner approval for [beta H3](../work-plan/beta-release-ready.md#1-finish-chat-and-first-run). Prerequisites: accepted slices 4b, 5b, 5c and H2.

**Already in place.** Pending approvals with decide controls in the task card, the confirmed result from the stream and the detail response, stream reconnect, one request per write with read-back instead of resend, and a bounded, redacted, plain-text result (slices 3, 4b, 5b, 5c).

**Objective.** Close the UI gaps only: a decision the owner takes in the chat stays visible at its task until the conversation is left or the page reloads; a task that waits for an approval while none is pending says so; a failed history read is shown as unavailable, and marks already shown history as possibly out of date, with a read-only retry; task goal, progress and next step are length-bounded.

**Non-goals.** Any Rust, schema or product API change, a new decision or task route, task controls in chat, model answers, Markdown or HTML rendering, closing WP18, live provider calls.

**Not covered: denial after a reload.** The task entry carries only pending approvals, and a denied read leaves the task waiting with wait reason `approval`, which an expired, withdrawn or just granted approval also shows. Naming the denial after a reload needs a product API change (the entry would carry the decision). That change is not part of this slice, so this part of beta H3 stays open.

**Contracts.** [Tasks and approvals in chat](../contracts/interface-live-contracts.md#tasks-and-approvals-in-chat) and [live chat](../contracts/interface-live-contracts.md#live-chat); UI contract 54 to 55. SQLite schema 46 and product API contract 24 unchanged. No ADR: no architectural trade-off.

**Allowed files.** `ui/packages/design-system/src/components/LiveChat.tsx`, `ui/apps/web/tests/live-chat.test.tsx`, `ui/apps/web/e2e/chat.spec.ts`, the UI contract version literals (`src/events.ts`, `tests/events.test.ts`, `tests/model-quota.test.tsx`), the interface contracts and their changelog, this brief, the package index and the roadmap.

**Acceptance checks.** Unit and end-to-end tests with fixtures: a pending approval and a denial are visible at the task; a waiting task without a pending approval does not claim a denial; the confirmed result shows live and after a reload; reload, a closed confirmation and a cancel with an unknown outcome send no further write; a failed history read shows the unavailable state and its retry only reads; long or markup-like values are bounded or refused and never rendered as markup. Keyboard and phone width for the retry. Prettier, lint, typecheck, unit and end-to-end tests pass.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

## Acceptance tests

- A conversation and its history survive a browser reload and a service restart, and belong to exactly one project.
- A follow-up reply uses the earlier turns; cancel stops a running reply without losing stored history.
- A tool action from chat passes the same policy, approval, budget and emergency-stop checks as a task.
- Chat adds no permission beyond those of the project.
- Fixture evidence and live evidence are recorded separately; no live call happens without its own authorization.

## Budget

Agreed per slice before execution.

## Slice history

- Slice 1, 2026-12-27: implemented as proposed on `wp18/projects-profiles` ([registry contracts](../contracts/registry-contracts.md), [ADR 0185](../adr/0185-wp18-project-registry.md)). Local fixture tests only; no live evidence. Open: the Q303 activation refusal; the interactive TTY wizard; copying a profile (Q307); a project created at run time is not served until a service is started for it, and the service does not read the registry.
- Slice 1 review, 2026-12-27: independent review found a broken `--help` doc comment, unrestricted project roots, case-sensitive ids with silent adoption of stored state, audit entries from the request with a dropped `allowed` failure, one redacted row failing a whole list, no credential screen and missing truncation and refusal tests. All fixed; rules in the [registry contracts](../contracts/registry-contracts.md). Local fixture tests only. Open: root limits are checked at creation only and the CLI does not know the vault location; the credential screen covers listed shapes only.

- Slice 2, 2026-12-27: implemented on `wp18/conversation-core` ([conversation contracts](../contracts/conversation-contracts.md), [ADR 0186](../adr/0186-wp18-conversation-core.md)); awaiting independent review. Local fixture tests only (`cargo test -p impkeeper-cli --test conversations`: real `serve`, loopback provider; restart, replay cursor, follow-up history, cancel, `local_only` and emergency-stop refusal); no live evidence. Not exercised by a test: broker-credential route, consent refusal, emergency stop during a reply. Open: no failover, quota reservation or cost evidence for replies; `spending_limit_eur` unenforced; `serve` serves one flagged project and applies the registry preset to conversations only.
- Slice 2 review, 2026-12-27: independent review verdict was "changes required": closed streams never noticed, messages over 65,536 bytes dropped unanswered, cancelled replies outside the limit and not awaited at shutdown, a reply able to start during shutdown, an unreadable emergency-stop state not ending a reply, `no_eligible_route` for a policy exclusion, streamed text taken from error responses and unsupported wire families, and a secret suffix leaking in streaming redaction. All fixed; the fixes were not re-reviewed. Tests added for the stream ping and close, the long message, emergency stop during a reply, consent refusal, send after shutdown, error status and redaction; the unreadable stop state and the cancelled-reply limit have none. Open: provider failures of replies are not written to breaker or quota state; no cost evidence or quota reservation; the task event stream also notices a closed client only on a write and is unchanged, because the web client's decoder rejects SSE comments; the chat UI (slice 3) must ignore them; the broker-credential route has no test of a successful reply.
- Slice 3, 2026-12-27: implemented on `wp18/chat-window` as proposed ([interface contract 50](../contracts/interface-contracts.md), [live chat](../contracts/interface-live-contracts.md#live-chat)). Fixtures only (`ui/apps/web/tests/live-chat.test.tsx`, `ui/apps/web/e2e/chat.spec.ts`); not tried against a running `serve`. Open: the history is rendered whole (at most 500 turns); the typed message is shared between conversations and dropped on reload.
- Slice 3 review, 2026-12-27: independent review approved; its findings (a send after a stopped stream left the reply stuck, a hook after an early return, a failed history load shown as loading, unknown create and cancel outcomes, a view switch while typing in the task view) are fixed, not re-reviewed; one test added for the stopped stream. Recorded as a limit: each tab holds a second long-lived connection. Local run after the fixes: format, lint, typecheck, 539 unit and 113 end-to-end tests passed.
- Slice 4a, 2026-12-28: implemented on `wp18/chat-tasks` as proposed ([conversation contracts](../contracts/conversation-contracts.md#tasks), [ADR 0188](../adr/0188-wp18-conversation-tasks.md)); implemented, awaiting independent review. Local fixture tests only (`cargo test -p impkeeper-cli --test conversations`: real `serve --ask-read`, loopback provider; start, pending approval, restart, decision, completion, replay, duplicate, foreign, emergency-stop and read-only refusals); no live evidence. Also changed: strict chat parsers in `ui/`. Open: a task under `serve` can only call `read_test_report` on the bound report, so tools chosen from chat do not exist yet; model-initiated task starts are not offered; entries carry no answer or tool result; not exercised by a test: the 32-task limit, denial and budget block of a task started from chat.
- Slice 4a review, 2026-12-28: independent review found that a task start skipped the project preset and route policy (blocking) and that a failed read-back after the committed write was audited as a denial. Both fixed (`local_only` refusal test added; the read-back failure has none); the fixes were not re-reviewed. Open: the plain task submit route ignores the registry preset; an agent profile's `autonomy_level` is enforced nowhere; stream polling loads the whole approvals table every 500 ms; a task read error closes the whole stream; the approval list is capped at 256 per project. CI 52192623350 on `30eb53c` failed once: the fixture restarted the service before the task was parked, leaving it `running` under its lease; fixed in the test (`b13ff9c`).
- Slice 4b, 2026-12-28: implemented on `wp18/chat-task-ui` as proposed ([interface contract 51](../contracts/interface-contracts.md), [tasks in chat](../contracts/interface-live-contracts.md#tasks-and-approvals-in-chat), [ADR 0189](../adr/0189-wp18-tasks-in-chat.md)); implemented; reviewed and accepted (see below). No Rust, schema or API change. Fixtures only (`ui/apps/web/tests/live-chat.test.tsx`, `ui/apps/web/e2e/chat.spec.ts`); not tried against a running `serve`. Scope item 4: tasks in chat done, model-initiated tools still open. Open: the task's answer and tool results are not shown in chat; a service killed between creating an approval and parking the task leaves it `running` until the lease expires (about 60 s, found in slice 4a CI).
- Slice 4b review, 2026-12-28: independent review found that a garbled or unmapped decision answer did not say the outcome is unknown, and that a failed read-back claimed the task was not listed. Both fixed (one test added for the garbled answer), as were four minor points (secret in the goal text, start response task id, pending-only approvals, contract table row); the fixes were not re-reviewed. Limit: only the identical goal in the same conversation reuses the task id, until a reload or project change.
- Slice 5a, 2026-12-28: implemented on `wp18/chat-task-proposals` as proposed ([conversation contracts](../contracts/conversation-contracts.md#proposals), [ADR 0190](../adr/0190-wp18-task-proposals.md)); implemented. Local fixture tests only (`cargo test -p impkeeper-cli --test conversations`: real `serve`, loopback provider); no live evidence, so whether a real model uses the tool sensibly is unknown. Not exercised by a test: the offer being withheld, the broker-credential route, a cancelled reply with a tool call. Open: the chat window shows no proposal, and a reply with a proposal and no text appears empty until slice 5b; the registry preset is still not re-checked by the runner.
- Slice 5a review, 2026-12-28: independent review accepted without blockers. Fixed: a stop unseen by the throttled check could still store a proposal; tool-call count, name and id were unbounded; a provider index could overflow; contract wording; tests added for the stop and for a credential split across argument deltas. The fixes were not re-reviewed. Open risk: `tools` is offered to every chat model without a capability check, so an OpenAI-compatible model that rejects `tools` would fail every reply, text-only ones included (not tried live).
- Slice 5b, 2026-12-28: implemented on `wp18/chat-proposals-ui` as proposed ([interface contract 52](../contracts/interface-contracts.md), [tasks in chat](../contracts/interface-live-contracts.md#tasks-and-approvals-in-chat)); implemented; independent review 2026-12-28 approved, low findings fixed (emptied goal, start elsewhere, buttons during a start, overwritten goal, tests), fixes not re-reviewed. No Rust, schema or API change, no new ADR. Fixtures only (`ui/apps/web/tests/live-chat.test.tsx`, `ui/apps/web/e2e/chat.spec.ts`); not tried against a running `serve` or a real model.
- Slice 5c, 2026-12-28: implemented on `wp18/chat-task-result` as proposed ([conversation contracts](../contracts/conversation-contracts.md#confirmed-result), product API 23, UI contract 53); implemented; independent review 2026-12-28 approved; findings (no test for a bad receipt in a task entry, weak result assertion, two contract doc gaps) fixed, not re-reviewed. Fixtures only (`cargo test -p impkeeper-cli --test conversations`, `live-chat.test.tsx`, `chat.spec.ts`); not tried against a real model. Not exercised by a test: an oversized receipt in a task entry (the shared reader is covered through the result route). Open: the model's answer text is still not stored.
- Slice 5d, 2026-12-28: implemented on `wp18/chat-result-history` as proposed ([conversation contracts](../contracts/conversation-contracts.md#results-in-the-history), [ADR 0191](../adr/0191-wp18-results-in-history.md)); accepted (see below). No schema, API or UI change. The `propose_task` description now says the call returns no result, instead of the model getting none. Local fixture run: `cargo test -p impkeeper-cli --test conversations`, 5 passed; no live evidence, so how a real model treats the block is unknown. Not exercised by a test: a task scope that refuses the route, a redacted (as opposed to unsupported) receipt on the history path, the byte bound with a results block.
- Slice 5d review, 2026-12-28: independent review approved without blockers. Fixed: the task-scope gate had no test; the contract and exposure finding overstated what that gate covers and missed a provider change across restarts. The fixes were not re-reviewed. Not exercised by a test: a redactable receipt on the history path, the history size bound with a results block, a real model. Open: a failed read of the conversation's task list leaves the results out silently.
- H2, 2026-12-28: implemented on `wp18/h2-direct-read` as proposed above; independent review findings fixed and the focused re-review approved. Local fixture tests only (`cargo test -p impkeeper-cli --test conversations`, 12 passed; `impkeeper-orchestrator --test runner_broker`, 24 passed; `impkeeper-storage --test storage`, 36 passed; `impkeeper-core --test docs_links`, 1 passed; fmt and clippy `-D warnings` on the three changed crates clean); no live evidence; accepted (see below).
- H3, 2026-12-28: implemented on `wp18/h3-chat-history` as proposed above; independent review findings fixed and the focused re-review approved. Fixtures only (local gates: 561 unit and 118 end-to-end tests passed, flake policy with 118 critical tests, build ok); not tried against a running `serve`; accepted (see below).

## Result

Slice 1 accepted under the standing owner approval: `b0f52df`, CI 52168292320, all four jobs green. Fixture evidence only; the review fixes were not re-reviewed. This closes neither the package nor a gate. Slice 2 (conversation core) accepted under the standing owner approval: `1b35ead`, CI 52177616022, all four jobs green. Fixture evidence only; the review fixes were not re-reviewed; open points are in the slice history. Slice 3 (chat window) accepted under the standing owner approval: `7feb96e`, CI 52185801553, all four jobs green. Fixture evidence only; not tried against a running `serve`. Slice 4a (tasks from chat, backend) accepted under the standing owner approval: `b13ff9c`, CI 52194390241, all four jobs green. Fixture evidence only; the review fixes were not re-reviewed; open points are in the slice history. Next: slice 4b (UI), not proposed. Slice 4b (tasks and approvals in chat) accepted under the standing owner approval: `7d47943`, CI 52199299506, all four jobs green. Fixture evidence only, not tried against a running `serve`; the review fixes were not re-reviewed. Scope item 4: tasks in chat done, model-initiated tools still open, so WP18 stays open. Slice 5a (a reply may propose a task, backend) accepted under the standing owner approval: `cc02a85`, PR 5, CI 52235184374, all four jobs green. Fixture evidence only, no live model; the review fixes were not re-reviewed. Slice 5b (proposals in the chat window) accepted under the standing owner approval: `c84b290`, PR 6, CI 52239385461, all four jobs green. Fixture evidence only, not tried against a running `serve` or a real model; the review fixes were not re-reviewed. Slice 5c (confirmed report result of a chat task) accepted under the standing owner approval: `ede29e1`, PR 7, CI 52243571974, all four jobs green. Fixture evidence only, not tried against a real model; the review fixes were not re-reviewed. Slice 5d (confirmed results in the chat history) accepted under the standing owner approval: `1c080e5`, PR 8, CI 52252601860, all four jobs green. Fixture evidence only, not tried against a real model; the review fixes were not re-reviewed. No further slice is proposed; WP18 stays open.

H1a (chat tool request boundary) accepted under the standing owner approval: PR 19, CI 52339855428, all four jobs green. Contract and fixture only, no production code and no live evidence; the review suggestions applied afterwards were not re-reviewed. The direct read was left to H2.

H2 (model-requested bound read through the task dispatcher) accepted under the standing owner approval: `dd166fc`, PR 20, CI 52351934815, all four jobs green. Fixture evidence only; `serve` configures no impact budget and quota is not re-checked after task creation, so the budget limit applies at task creation only; the 32-task limit is not exercised on this path; the focused re-review of the review fixes approved.

H3 (approval, denial and confirmed result in the chat history; UI contract 55) accepted under the standing owner approval: `a30a768`, PR 21, CI 52360616517, all four jobs green. Fixture evidence only, not tried against a running `serve`; a denial is still not named after a reload (needs a product API change) and stays open; the review fixes were re-reviewed (focused re-review approved). S1 (setup core steps, WP01) is next; WP18 stays open.

## Live evidence — chat proposal and follow-up (2026-12-28)

Owner-run on the owner's release of live calls; the agent session made none. The script `~/.local/share/impkeeper/live-chat-run.sh` (SHA-256 prefix `30a831cbd739`, outside the repository, rehearsed beforehand against a loopback fixture) ran `serve` with a primary-only copy of the seeded route: `deepseek-flash` (`DeepSeek-V4.1-Flash-1214`) at `api.deepseek.com`, no failover. Run directory `live-run/wp18-chat-20261228T082532Z`, `result.txt` SHA-256 prefix `f51e0410e698`: 12 `ok`, 0 `FAIL`.

- Asked to find the failing test and propose a task, the model answered with a `propose_task` call and no text (59 output tokens). Proposed goal: "Read the bound test report, identify the failing test and its file and line, and answer with a verified citation."
- The script started that goal as a task, which completed with the fixture report as confirmed result.
- To the follow-up the model answered "The failing test is `rejects_empty_name`, in `src/validation.rs` at line 27." (74 output tokens).
- 4 allowed primary credential uses, no vault credential in the run directory, source route and stores unchanged.

Limits: one run, one model, one fixture project and a first message that asks for a proposal outright. It does not show how often the model proposes unprompted, behaviour with long histories or untrusted result strings, the chat window, or cost and input tokens. It closes neither the package nor a gate.
