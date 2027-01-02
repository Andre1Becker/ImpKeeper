# Conversation contracts (WP18 slices 2, 4a, 5a, 5c, 5d and H2)

Product API contract 28, SQLite schema 51. No tool runs inside a reply; no attachments or branching. A reply may [propose a task](#proposals); only the owner [starts one](#tasks).

## Scope

A conversation belongs to exactly one project (Q352). `impkeeper serve --api-write` serves conversations of its `--project` only, and only when the registry holds a project with exactly that id ([registry contracts](registry-contracts.md)); otherwise `unknown_project`. The project's agent profile supplies the persona (its `instructions`, or `You are <name>.`) and the preferred model. A read-only service serves no conversation route.

## Records

Conversation: `conversation_id` (`c-` and 32 hex characters), `project_id`, `title` (1–120 characters, default `New conversation`), `model` (chosen model or `null`), `created_at`.

Turn: `turn_no` (from 1, contiguous), `role` (`user`, `assistant`), `content`, `status` (`streaming`, `complete`, `cancelled`, `failed`), `reason`, `model`, `model_version`, `input_tokens`, `output_tokens` (provider reported, else `null`), `created_at`, `updated_at`, `proposal` (`null` or `{"goal", "task_id"}`, see [Proposals](#proposals)).

A message creates a `complete` user turn and a `streaming` assistant turn in one transaction. An assistant turn leaves `streaming` once and never changes again. Partial text of a cancelled or failed reply is kept. Replies still `streaming` when the service starts become `failed` with `interrupted`.

## Routes

All below `/api/v1/projects/{project}/conversations`, owner session only, no query except `cursor` on the stream. Writes need the CSRF token and allowed origin like other product writes. Every response carries `contract_version`.

| Method and path | Request body | Response |
|---|---|---|
| `GET` | — | 200 `conversations` (newest first), `models` (selectable ids), `profile_model` |
| `POST` | `{"title"?}` | 201 `conversation` |
| `GET /{id}` | — | 200 `conversation`, `turns`, `tasks`, `cursor` |
| `POST /{id}/messages` | `{"text", "model"?}` | 202 `user_turn`, `turn` |
| `POST /{id}/cancel` | `{}` | 200 `turn` |
| `POST /{id}/tasks` | `{"task_id", "goal", "proposal_turn_no"?}` | 201 `task` (one [task entry](#tasks)) |
| `GET /{id}/events?cursor=` | — | event stream |

Unknown body fields are refused.

## Model choice

The selectable models are the route's model and each `serve --chat-model ID@VERSION`, all on the same route, account and credential reference. Order: `model` of the message (then remembered on the conversation), the conversation's model, the profile's preferred model, the route's model. A chosen or preferred model that is not selectable is refused (`model_not_available`); nothing substitutes it. The capability registry's consent decides at call time, as for tasks; without it the turn fails with `consent_required`.

## Events and replay cursor

`GET /{id}/events` sends server-sent events named `conversation_event`; `id` is the sequence, `data` is `{"contract_version", "cursor", "event"}`. `event` is `{"seq", "conversation_id", "turn_no", "kind", "data"}`:

- `kind: "turn"` — `data` is the whole turn, sent when it is created and when it ends.
- `kind: "delta"` — `data.text` is appended to the `content` of turn `turn_no`.

Sequences ascend and may skip numbers. The cursor is signed with the database's cursor key and bound to project and conversation. Without a cursor the stream starts at the first event. To reload, read `GET /{id}` and subscribe with its `cursor`; to reconnect, send the last received cursor. A foreign, altered or future cursor is `invalid_cursor`. Events are not pruned in this contract version, so there is no resync frame. A quiet stream sends the SSE comment `: ping` about every 3 seconds, which clients ignore; a failed write closes the stream.

## Tasks

The owner starts a task with `POST /{id}/tasks`. A model reply can [propose](#proposals) one; the only task it can start is the fixed [bound read](#model-tool-request-boundary). `task_id` and `goal` follow the rules of the [task submit route](product-api-contracts.md), and the task is created by the same storage submission (`queued`, with the goal in its step-0 checkpoint). The task, its link to the conversation and the emergency-stop check are one transaction. From then on it is an ordinary task: the service loop, runner, policy, approvals, budgets, emergency stop and task controls treat it like any other. The conversation adds no permission.

Unlike the task submit route, this route needs the conversation's registry project, refuses while the emergency stop is active, and applies the reply [gates](#gates) to the project before writing: preset and stored route policy, breaker, persistent fault and quota stage for the service's default chat model, with `task_id` as the task scope. A refusal (`provider_policy_denied`, `no_eligible_route`, `new_work_moved`) writes nothing. If the task is committed but reading it back fails, the answer is `source_unavailable` and the write is audited as allowed; read the conversation before retrying. A task id that exists answers `task_already_exists` and nothing is linked, so a client with an unknown outcome reads the conversation instead of choosing a new id. A conversation holds at most 32 tasks.

A task entry is read from the existing records on every request; only the link is stored:

| Key | Content |
|---|---|
| `after_turn_no` | turns the conversation held when the task was started (position in the history) |
| `created_at` | when it was started |
| `goal` | goal of the latest checkpoint (owner-only route; the task routes do not return it) |
| `task` | the nine-key task summary of the task routes (status, step, version, wait reason) |
| `progress`, `next_step` | from the latest checkpoint |
| `approvals` | this task's pending approvals in the sixteen-key shape of the approval inbox |
| `latest_approval` | `null`, or `{"approval_id", "status"}`: the [newest approval record](#latest-approval) of this task |
| `result` | `null`, or `{"test", "file", "line"}`: the [confirmed report citation](#confirmed-result) |

`GET /{id}` lists the entries oldest first. The owner decides an approval with the existing `POST /api/v1/projects/{project}/approvals/{approval_id}/decision` route. Entries do not carry the model's answer text, which is not stored, or any tool result other than `result`. Of a task only its confirmed result is [sent to the model](#results-in-the-history).

The stream sends `conversation_task` events, `data` being `{"contract_version", "conversation_id", "task": <entry>}`: all entries after connecting, then an entry whenever it differs from the last one sent (checked about every 500 ms). They have no `id` and no sequence and do not move the cursor. They are current state, not history: states between two checks are not sent.

### Latest approval

Since product API contract 27. The newest record (highest store sequence) of the approval store whose project and task are the entry's, whatever its status: `pending`, `approved`, `denied`, `invalidated`, `consumed` or `expired`. It is read in the same snapshot as `approvals`, so a denial is still shown after a reload or restart. It carries no scope, parameters, actor, reason or time, and is `null` when the task has no record or the service holds no approval store.

`status` is the stored state, not authority: an `approved` record older than an emergency stop can no longer be used, and a `pending` record past its expiry stays `pending` until something acts on it. A withdrawn and a materially changed record both read `invalidated`.

### Confirmed result

`result` is the report citation behind the newest `effect_confirmed` event of a `completed` task, read with the code of the [contract-17 result route](product-api-contracts.md): confirmed journal state, at most `PRODUCT_RESULT_MAX_BYTES` (4096) bytes, exactly the key `report` with valid citation fields, and unchanged by the redactor. It is `null` while the task is not completed and whenever the receipt is missing, unconfirmed, unsupported, unreadable or would be redacted; that never fails the detail response or the stream. It is what the bound report read confirmed, not a model answer.

### Results in the history

A reply request appends to its one system message a labelled block: a JSON array of the non-`null` `result` values of this conversation's tasks, oldest first, stated to be untrusted data from a tool result and not instructions. Nothing else of a task is sent (no goal, id, progress or answer), no message is added, and nothing is stored: the values are read at send, so without a confirmed result the request is unchanged. A result is left out when it is `null` by the rules above, and when the reply's route does not pass the [gates](#gates) with that task's id as task scope; neither fails the reply. The gates of the reply itself apply first, so a refused reply sends nothing. The task-scope gate covers this block only: an earlier reply that repeated the values is a stored turn and is resent as history, also after the task's policy or the chat model changes.

### What a task can do under `serve`

The service loop runs one task at a time through the report runner. Its only tool is `read_test_report` on the file bound by `serve --report`; the goal does not select another tool or file, and a task whose model answers without a verified report citation fails. The read is approved automatically unless the service runs with `--ask-read`, so only then does an approval appear. Delegation, shell, browser, file-change and MCP tools are not reachable from such a task.

## Proposals

A reply request offers `propose_task` with the single string argument `goal`, and possibly the [bound read](#model-tool-request-boundary). A call is not an action: it creates and starts no task, grants nothing, and the call returns no result to the model (a task the owner starts may later add its [confirmed result](#results-in-the-history)). The tool description states the limits of [what a task can do](#what-a-task-can-do-under-serve).

The tool is offered only where the start could be accepted at send time: write-capable service, emergency stop off, project route [gates](#gates) passed for the default chat model, fewer than 32 tasks in the conversation. The gates are checked again at start. Only wire formats that stream can reply at all (today OpenAI chat), and that one carries tools.

A call is stored as the `proposal` of its assistant turn when the reply ends `complete`: `goal` under the rules of the task submit route (1–512 characters, one line, not blank) and `task_id` `null`. Project and conversation scoped, at most one per turn (the first valid call), so at most 250 per conversation. Ignored without any text of the call: another tool name, extra or missing arguments, an invalid or oversized goal, a goal holding a configured secret, and a call holding the call's credential. Arguments that are not JSON fail the turn with `malformed`, keeping the text. A reply with a proposal and no text is `complete`; a reply with neither is `failed` with `empty_reply`. A cancelled or failed reply stores no proposal. The storage write re-reads the emergency stop: a reply with a proposal that ends while it is active is `cancelled` with `emergency_stop_active`. Turns without text are not sent as history, so the model is not told about earlier proposals.

The proposal is part of the turn in the detail response and in the `turn` stream event. To start it, the owner sends `POST /{id}/tasks` with `proposal_turn_no`. The task, the link, the emergency-stop check and setting `proposal.task_id` are one transaction, and a new `turn` event follows. A turn without a proposal is `not_found`, a started one `proposal_started`; a repeated `task_id` stays `task_already_exists`; each writes nothing. `goal` is the request's, so the owner may change it. Without `proposal_turn_no` the proposal is not marked.

## Model tool request boundary

A model tool request asks the service to perform an operation. It is not a task proposal and carries no owner authority. The only operation is the bound `read_test_report` with an empty JSON object as arguments ([ADR 0192](../adr/0192-wp18-model-requested-read.md)). Neither a model argument nor free-form reply text selects a project, path, task, goal, approval or credential.

The tool is offered as a second tool of a reply only when `propose_task` is offered too (see [Proposals](#proposals)) and the report binding is usable: the registry project's root is the directory `serve --project-root` names, and `serve --report` is an existing regular file inside it.

An accepted call creates one ordinary [task](#tasks), as if the owner had started it, when the reply ends `complete`: `task_id` is `read-<32 hex digits of the conversation id>-<turn number>` and the goal is written by the service from the bound report name. The binding and the reply [gates](#gates) for the default chat model, with that task id as task scope, are checked again at that moment. The turn's end, the task, its link and the emergency-stop check are one transaction; a reply that ends while the stop is active is `cancelled` with `emergency_stop_active` and creates nothing, and a cancelled or failed reply creates nothing. A call grants nothing: the task passes the same policy, approval, budget, emergency-stop and lease checks as any task, and its read happens only if the task run's own model asks for it. The call returns no result to the model.

At most one tool call of a reply is used, the first valid one of either tool. Refused, without creating a task or proposal and without any text of the call: a call that was not offered, another tool name, arguments other than `{}`, an unusable binding, a later call. Arguments that are not JSON fail the turn with `malformed`. A reply with an accepted call and no text is `complete`. Empty or whitespace arguments are read as `{}`.

An accepted `read_test_report` call can still be refused when the reply ends: an unusable binding, a route or quota gate of the new task, the task limit, a taken task id or a goal the redactor or length rule refuses. No task is created; a reply with text stays `complete`, one without is `failed` with `empty_reply`. An active emergency stop wins over such a refusal (`cancelled`, `emergency_stop_active`). A store failure while creating the task ends the turn `failed` with `source_unavailable`, with or without text.

The quota and route gates above are checked when the task is created and revalidated through the same shared route gate for every conversation-linked task at phase entry and before every provider turn (fresh and continuation phases); a refused revalidation fails the task with the gate label (`provider_policy_denied`, `new_work_moved` or `no_eligible_route`) before the refused provider request. A refusal at entry happens before any tool effect or journal entry; a continuation-turn refusal after a confirmed read keeps that confirmed read but spends no further provider request, tool effect or journal entry. `serve --impact-budget` configures the existing host-policy impact budget for the served project (runner contract 43); a configured over-budget read parks in the `budget` wait before the provider turn, and without a configured budget nothing is evaluated or written.

## Gates

Gates for replies and task starts (task specifics: see [Tasks](#tasks)). A reply is checked at send, before anything is stored: registry project, model, message, project preset and stored route policy, breaker, persistent fault and quota stage (global, project and task scopes, the conversation id standing for the task id), and the emergency stop. The preset `local_only` excludes the external route (`provider_policy_denied`); `approved_providers` and `restricted` need a stored allowed-provider list that contains the route's provider.

At call time the reply uses the service's credential source, broker grant and consent gate with agent `synapbench-runner`, tool `provider`, operation `generate` and the conversation id as `task_id`. A grant bound to one task id does not cover a conversation. The only tools sent are [`propose_task`](#proposals) and the [bound read](#model-tool-request-boundary). An emergency stop during a reply ends it as `cancelled` with `emergency_stop_active`.

Request messages, reply text and responses pass the service redactor; reply text also passes the call credential's redaction, across chunk borders. A message or title containing a configured secret is refused (`secret_in_message`). Audit rows hold the route and action, never text.

## Refusals

| Status | Labels |
|---|---|
| 400 | `invalid_body`, `invalid_query`, `invalid_cursor`, `model_not_available`, `secret_in_message` (message or title; a goal with a secret is `invalid_body`) |
| 403 | `owner_required`, `provider_policy_denied` |
| 404 | `unknown_project`, `not_found` |
| 409 | `reply_in_progress`, `no_reply_running`, `reply_limit`, `conversation_limit`, `conversation_full`, `no_eligible_route`, `new_work_moved`, `emergency_stop_active`, `task_already_exists`, `task_limit`, `proposal_started` |
| 503 | `source_unavailable` |

## Limits

200 conversations per project, 500 turns per conversation, 32,000 characters per message, 4 running replies per service, `serve --chat-max-output-tokens` (default 2048). The message, the [results block](#results-in-the-history) and the newest turns up to 200,000 bytes are sent as history; failed replies are not sent. The messages route accepts request bodies up to 400,000 bytes; other routes keep 65,536 bytes. Cancelled replies count toward the running limit until their call has ended.

## Not covered

No failover, quota reservation or cost evidence for replies; `spending_limit_eur` is not enforced here or for tasks. Provider failures of replies are not written to the breaker or quota state, so later admission does not learn from them. The provider's idle timeout applies. The registry preset is checked for replies and at the start of a task from a conversation; the plain task submit route ignores it. A conversation-linked task re-checks the same shared route gate before each provider turn; the runner does not check the preset for other tasks. An agent profile's `autonomy_level` is enforced nowhere. Stream polling loads the whole approvals table about every 500 ms, a task read error closes the whole stream, and the approval list behind the entries is capped at 256 per project. The registry's project root is compared with `serve --project-root` only for the [bound read](#model-tool-request-boundary).
