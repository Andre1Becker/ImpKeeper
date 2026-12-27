# Conversation contracts (WP18 slice 2)

Product API contract 20, SQLite schema 43. Text only: no tools, tasks, attachments or branching.

## Scope

A conversation belongs to exactly one project (Q352). `impkeeper serve --api-write` serves conversations of its `--project` only, and only when the registry holds a project with exactly that id ([registry contracts](registry-contracts.md)); otherwise `unknown_project`. The project's agent profile supplies the persona (its `instructions`, or `You are <name>.`) and the preferred model. A read-only service serves no conversation route.

## Records

Conversation: `conversation_id` (`c-` and 32 hex characters), `project_id`, `title` (1–120 characters, default `New conversation`), `model` (chosen model or `null`), `created_at`.

Turn: `turn_no` (from 1, contiguous), `role` (`user`, `assistant`), `content`, `status` (`streaming`, `complete`, `cancelled`, `failed`), `reason`, `model`, `model_version`, `input_tokens`, `output_tokens` (provider reported, else `null`), `created_at`, `updated_at`.

A message creates a `complete` user turn and a `streaming` assistant turn in one transaction. An assistant turn leaves `streaming` once and never changes again. Partial text of a cancelled or failed reply is kept. Replies still `streaming` when the service starts become `failed` with `interrupted`.

## Routes

All below `/api/v1/projects/{project}/conversations`, owner session only, no query except `cursor` on the stream. Writes need the CSRF token and allowed origin like other product writes. Every response carries `contract_version`.

| Method and path | Request body | Response |
|---|---|---|
| `GET` | — | 200 `conversations` (newest first), `models` (selectable ids), `profile_model` |
| `POST` | `{"title"?}` | 201 `conversation` |
| `GET /{id}` | — | 200 `conversation`, `turns`, `cursor` |
| `POST /{id}/messages` | `{"text", "model"?}` | 202 `user_turn`, `turn` |
| `POST /{id}/cancel` | `{}` | 200 `turn` |
| `GET /{id}/events?cursor=` | — | event stream |

Unknown body fields are refused.

## Model choice

The selectable models are the route's model and each `serve --chat-model ID@VERSION`, all on the same route, account and credential reference. Order: `model` of the message (then remembered on the conversation), the conversation's model, the profile's preferred model, the route's model. A chosen or preferred model that is not selectable is refused (`model_not_available`); nothing substitutes it. The capability registry's consent decides at call time, as for tasks; without it the turn fails with `consent_required`.

## Events and replay cursor

`GET /{id}/events` sends server-sent events named `conversation_event`; `id` is the sequence, `data` is `{"contract_version", "cursor", "event"}`. `event` is `{"seq", "conversation_id", "turn_no", "kind", "data"}`:

- `kind: "turn"` — `data` is the whole turn, sent when it is created and when it ends.
- `kind: "delta"` — `data.text` is appended to the `content` of turn `turn_no`.

Sequences ascend and may skip numbers. The cursor is signed with the database's cursor key and bound to project and conversation. Without a cursor the stream starts at the first event. To reload, read `GET /{id}` and subscribe with its `cursor`; to reconnect, send the last received cursor. A foreign, altered or future cursor is `invalid_cursor`. Events are not pruned in this contract version, so there is no resync frame. A quiet stream sends the SSE comment `: ping` about every 3 seconds, which clients ignore; a failed write closes the stream.

## Gates

Checked at send, before anything is stored: registry project, model, message, project preset and stored route policy, breaker, persistent fault and quota stage (global, project and task scopes, the conversation id standing for the task id), and the emergency stop. The preset `local_only` excludes the external route (`provider_policy_denied`); `approved_providers` and `restricted` need a stored allowed-provider list that contains the route's provider.

At call time the reply uses the service's credential source, broker grant and consent gate with agent `synapbench-runner`, tool `provider`, operation `generate` and the conversation id as `task_id`. A grant bound to one task id does not cover a conversation. No tools are sent. An emergency stop during a reply ends it as `cancelled` with `emergency_stop_active`.

Request messages, reply text and responses pass the service redactor; reply text also passes the call credential's redaction, across chunk borders. A message or title containing a configured secret is refused (`secret_in_message`). Audit rows hold the route and action, never text.

## Refusals

| Status | Labels |
|---|---|
| 400 | `invalid_body`, `invalid_query`, `invalid_cursor`, `model_not_available`, `secret_in_message` |
| 403 | `owner_required`, `provider_policy_denied` |
| 404 | `unknown_project`, `not_found` |
| 409 | `reply_in_progress`, `no_reply_running`, `reply_limit`, `conversation_limit`, `conversation_full`, `no_eligible_route`, `new_work_moved`, `emergency_stop_active` |
| 503 | `source_unavailable` |

## Limits

200 conversations per project, 500 turns per conversation, 32,000 characters per message, 4 running replies per service, `serve --chat-max-output-tokens` (default 2048). The newest turns up to 200,000 bytes are sent as history; failed replies are not sent. The messages route accepts request bodies up to 400,000 bytes; other routes keep 65,536 bytes. Cancelled replies count toward the running limit until their call has ended.

## Not covered

No failover, quota reservation or cost evidence for replies; `spending_limit_eur` is not enforced here or for tasks. Provider failures of replies are not written to the breaker or quota state, so later admission does not learn from them. The provider's idle timeout applies. The registry preset is applied to conversations only, not to tasks, and the registry's project root is not compared with `serve --project-root`.
