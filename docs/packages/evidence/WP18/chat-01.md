# WP18 · Chat 01

[Index](../../WP18-conversations.md) · [Next](chat-02.md)

## Slice 1 proposal — lean projects and agent profiles

Recorded before implementation under the standing owner approval.

**Objective.** Create, list and select projects and agent profiles through the CLI, the product API and the live UI.

**Non-goals.** Conversations, agent profile templates (Q307), setup record and first-run wizard, interactive TTY wizard, editing or deleting records, security or autonomy overrides, enforcement of the stored preset, autonomy level, data class or preferred model, budgets, knowledge indexing, serving more than one project per service.

**Contracts.** New [registry contracts](../../../contracts/registry-contracts.md): records, validation, defaults, manifest version 1 and routes. SQLite schema 42 (additive; `tasks.project_id` gets no foreign key, so existing ids stay valid). Product API contract 19.

**Allowed files.** `migrations/0042_*`; `crates/impkeeper-storage`, `crates/impkeeper-core` (schema version), `crates/impkeeper-security` (`product_api.rs`, `remote.rs`), `crates/impkeeper-cli` (command, tests, schema-version expectations); `Cargo.toml`/`Cargo.lock` (`toml` parser); `ui/packages/design-system`, `ui/apps/web`; contract docs, ADR, this brief, roadmap and indexes. Added during implementation: schema and contract version expectations in existing tests of all crates and in `scripts/mvp/`.

**Budget.** One implementation session; no live provider calls, no paid services.

**Stated, open deviation from Q303.** Q303 refuses `project new`/`profile new` before setup activation. No setup record exists yet and Q355 orders this slice before the wizard, so the commands run without that check. It stays open until WP01 delivers the setup record. Update: WP01 setup slice 6 adds the refusal while a started setup is not activated; installations without a setup record stay unrestricted ([WP01](../../WP01-foundation.md)).

## Slice 2 proposal — conversation core

Recorded before implementation under the standing owner approval.

**Objective.** Persistent conversations per registry project with stored turns, streamed assistant replies, model choice and cancel over the product API. The project's agent profile supplies persona and preferred model.

**Non-goals.** Tools, tasks or approvals in chat (slice 4), chat UI (slice 3), attachments, branching, voice, a CLI surface, renaming or deleting conversations, failover between routes, quota reservations and cost evidence for chat, serving more than one project per service.

**Contracts.** New [conversation contracts](../../../contracts/conversation-contracts.md): conversation and turn records, stream events, replay cursor, gates and limits. SQLite schema 43 (additive). Product API contract 20. [ADR 0186](../../../adr/0186-wp18-conversation-core.md).

**Allowed files.** `migrations/0043_*`; `crates/impkeeper-storage`, `crates/impkeeper-core` (schema version, streaming redaction), `crates/impkeeper-providers` (incremental text callback), `crates/impkeeper-orchestrator` (chat service), `crates/impkeeper-security` (`product_api.rs`, `remote.rs`), `crates/impkeeper-cli` (`serve`, tests, version expectations); version expectations in existing tests, `scripts/mvp/` and `ui/`; contract docs, ADR, this brief and indexes.

**Budget.** One implementation session; fixture providers only, no live provider calls, no paid services.

## Slice 3 proposal — chat window

Recorded before implementation under the standing owner approval.

**Objective.** In the live view (`?live=1`) the owner can list and create conversations of the connected project, read their history, send a message with a chosen model, watch the reply stream in and cancel it. Chat is the first centre view when the service serves conversations; otherwise the task view stays first and chat states why it is unavailable.

**Non-goals.** Tools, tasks or approvals in chat (slice 4), Markdown or HTML rendering (replies are shown as plain text), attachments, branching, voice, renaming or deleting conversations, a chat in the fixture shell, any change to the product API, schema or Rust code.

**Contracts.** The [conversation contracts](../../../contracts/conversation-contracts.md), unchanged. The client parses responses strictly, ignores SSE comments, resubscribes with the last cursor and never resends a write whose outcome is unknown.

**Allowed files.** `ui/` (design system, web app, tests, flake policy, `README.md`); contract docs if the UI contract version moves, this brief, roadmap and indexes.

**Acceptance checks.** A reload shows the stored history; streamed text appears once, also after a reconnect; cancel keeps the partial reply; refusals are shown with a readable reason and keep the typed message; switching the project or ending the session drops chat data; the composer and list work by keyboard and at phone width.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

## Slice 4a proposal — tasks from a conversation (backend and contract)

Recorded before implementation under the standing owner approval. Scope item 4 is split: 4a is the backend and contract, 4b the UI.

**Objective.** The owner starts a task from a conversation over the product API. The task is submitted through the existing task submission path, so the runner, approvals, budgets and emergency stop treat it like any task. The conversation-to-task link is durable and project-scoped; history and stream show the task's status, progress and pending approvals, read from the existing records.

**Non-goals.** Model-initiated tool calls (carry-forward), tools inside a reply, rendering in the chat window (slice 4b), a new decision route, new tools or a new runner, sending task results to the model as chat history, linking existing tasks, a CLI surface.

**Contracts.** [Conversation contracts](../../../contracts/conversation-contracts.md) extended: `POST /{id}/tasks`, `tasks` in the detail response, `conversation_task` stream frames. SQLite schema 44 (additive link table). Product API contract 21. A new ADR.

**Allowed files.** `migrations/0044_*`; `crates/impkeeper-storage`, `crates/impkeeper-core` (schema version), `crates/impkeeper-orchestrator` (chat service), `crates/impkeeper-security` (`product_api.rs`, `remote.rs`), `crates/impkeeper-cli` (tests); version expectations in existing tests, `scripts/mvp/` and `ui/`; in `ui/` also the strict chat parsers so that the chat window accepts the new fields; contract docs, ADR, this brief and indexes.

**Acceptance checks.** A real `serve` with a loopback provider: start a task from a conversation, see it with progress and a pending approval, decide it on the existing route, restart the service and replay. Refused: foreign project or conversation, emergency stop, read-only service, a repeated task id (no duplicate).

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

## Slice 4b proposal — tasks and approvals in the chat window

Recorded before implementation under the standing owner approval.

**Objective.** In the live chat view the owner starts a task from the current conversation by an explicit, confirmed action separate from sending a message, sees the linked tasks in the history with status and progress, live and after a reload, and decides their pending approvals there through the existing decision route with the existing approval controls.

**Non-goals.** Model-initiated tool calls, any change to Rust code, schema or product API, a new decision route, the task's answer or tool results in chat, task controls (pause, stop, resume) in chat.

**Contracts.** [Conversation contracts](../../../contracts/conversation-contracts.md), unchanged: the client parses task entries and `conversation_task` frames strictly and never resends a write whose outcome is unknown.

**Allowed files.** `ui/` (design system, web app tests, flake policy, `README.md`); interface contract docs if the UI contract version moves, an ADR if a trade-off arises, this brief and indexes.

**Acceptance checks.** A started task appears linked with status and progress, updates from the stream and survives a reload; approving or denying needs a confirmation that names the scope hash and sends one request; refusals show readable text and keep the typed goal; an unknown outcome is not resent; the UI says that such a task can only read the bound test report; keyboard and phone width work.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

**Open point from slice 4a CI (no code here).** A service killed between creating an approval and parking the task leaves it `running` until the lease expires (about 60 s).

## Slice 5a proposal — a reply may propose a task (backend and contract)

Recorded before implementation under the standing owner approval. Model-initiated tools are split: 5a is the backend and contract, 5b the UI.

**Objective.** A reply request offers exactly one tool, `propose_task(goal)`. A call creates and starts nothing and grants nothing: it is stored as a proposal of that assistant turn, shown in conversation detail and in the stream. Only the owner starts it, through the existing `POST /{id}/tasks`, optionally naming the proposal so that it is marked started once.

**Non-goals.** Any other tool, a tool result sent back to the model, tasks started by a model, editing or dismissing proposals, rendering in the chat window (slice 5b).

**Contracts.** [Conversation contracts](../../../contracts/conversation-contracts.md#proposals). SQLite schema 45 (additive). Product API contract 22. [ADR 0190](../../../adr/0190-wp18-task-proposals.md).

**Allowed files.** `migrations/0045_*`; `crates/impkeeper-storage`, `-core` (schema version), `-providers`, `-orchestrator`, `-security`, `-cli`; version expectations in existing tests, `scripts/mvp/` and `ui/` (in `ui/` only strict chat parsers and versions, no rendering); contract docs, ADR, this brief and indexes.

**Acceptance checks.** A real `serve` with a loopback provider: a reply with a tool call yields a proposal in detail and stream; no task exists before the owner starts it; the start creates exactly one linked task; a restart keeps the proposal; a malformed call and a goal holding a secret create nothing; text-only replies are unchanged.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.
