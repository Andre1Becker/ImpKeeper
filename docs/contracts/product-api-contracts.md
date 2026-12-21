# SynapBench product API contracts (WP13)

**Status:** version 2 contract (`PRODUCT_API_CONTRACT_VERSION = 2`) recorded 2026-12-21 under the standing owner approval with [ADR 0097](../adr/0097-wp13-product-api-task-controls.md) for the first WP13 write/control slice (task submission and stop, cancel and resume controls with fresh reauthentication); version 1 was recorded 2026-12-20 under [ADR 0081](../adr/0081-wp13-product-api-durable-stream.md) for the WP13 first read-only slice (versioned product API contract and durable task/event stream binding), and the WP05 service exposure (ADR 0093) serves the same read resources and reports `contract_version: 2` after this bump. It extends the [security contracts](security-contracts.md) remote boundary and the [foundation contracts](foundation-contracts.md) event replay contract. SQLite schema 32, `API_SCHEMA_VERSION = 1` and the replay cursor format (`CURSOR_VERSION = 1`) are unchanged; no migration is added. Changes require a recorded version bump or an ADR.

All evidence for this version is local fixture evidence: loopback TLS with generated certificates (and the plain-HTTP loopback service boundary of ADR 0093), temporary SQLite fixture databases, an injected fixed clock and a synthetic canary. No live provider, account, credential, paid call, product server deployment or network egress exists.

## Authorization boundary

- Every route is served under the existing WP02 `/api/v1` remote boundary. All `/api/v1/...` routes require a valid per-device session cookie; anonymous or expired/revoked sessions return `401`.
- Stream subscriptions (`.../events`) additionally require the session `X-CSRF-Token` header and an allowlisted `Origin`, exactly as the WP02 remote contract requires for streams. Token/session/cookie/access-token query parameters are rejected (`400`).
- Project scope is server-derived from the authenticated session's `allowed_projects`, which a newly enrolled session receives from the server-configured `RemoteConfig::allowed_projects` allowlist (an empty allowlist grants no project). A project outside that list returns `403 {"error":"project not allowed"}` before any task, control or stream handler when the request matches a routed project path; malformed paths outside the routed shapes return `404`, and on a `product_read_only` instance every unmatched or non-read route returns `403 {"error":"route_not_allowed"}`.
- A task that does not exist in the requested project (including a task that exists in another project) returns `404 {"error":"not_found"}` without a cross-project existence oracle. Missing or foreign task IDs are indistinguishable.

## Routes and exact shapes

Constants live in `synapbench_security::product_api`: `PRODUCT_API_CONTRACT_VERSION = 2`, `PRODUCT_TASK_LIST_LIMIT = 256`, `PRODUCT_TASK_KEYS`, `PRODUCT_EVENT_KEYS`, `PRODUCT_FRAME_KEYS` and the fixed error labels. Every response body uses the exact documented key set; unknown or forged query parameters, an empty `cursor` value or a duplicated `cursor` parameter return `400 {"error":"invalid_query"}`.

### `GET /api/v1/projects/{project}/tasks`

Task listing in ascending `task_id` order, capped at `PRODUCT_TASK_LIST_LIMIT = 256` entries. Body keys: `contract_version`, `project_id`, `tasks`, `truncated`.

- `contract_version`: `2`.
- `project_id`: the request project (echo of the authorized scope).
- `tasks`: at most 256 task summary objects, sorted ascending by `task_id`.
- `truncated`: `true` only when the project contains more than 256 tasks; the first 256 are returned.

Each task summary object has exactly these nine keys: `task_id`, `status`, `step`, `version`, `attempt`, `wait_reason` (string or `null`), `resume_policy` (`auto` or `manual`), `next_eligible_at` (integer or `null`), `updated_at` (unix seconds).

### `GET /api/v1/projects/{project}/tasks/{task}`

Task detail for one task in the authorized project. Body keys: `contract_version`, `task`. `task` has the same nine-key summary shape. Missing or foreign-project tasks return `404 {"error":"not_found"}`. No checkpoint payloads, hidden reasoning, credentials or provider session fields are exposed by this route.

### `GET /api/v1/projects/{project}/tasks/{task}/events`

Server-Sent Events stream over the stored WP01 task events, with an optional signed replay cursor: `?cursor=<signed cursor>`. The `cursor` value accepts only ASCII alphanumerics, `.`, `-` and `_`.

Before any SSE header is written the server validates the task and cursor against the stored event stream:

- Unknown task: `404 {"error":"not_found"}`.
- Malformed, tampered, unsupported-version or future cursor: `400 {"error":"invalid_cursor"}`.
- Cursor signed for another project or another task: `403 {"error":"cursor_binding_mismatch"}`.
- Retention floor above the cursor's next expected sequence (a gap the server cannot fill): `409 {"error":"resync_required","min_seq":<retained floor>}`. A request without a cursor behaves like sequence `0`, so it also returns `resync_required` when the retention floor is above `1`.
- Data source failure (for example a missing cursor-signing key): `503 {"error":"source_unavailable"}`.

On success the response is `200` with `Content-Type: text/event-stream`, `Cache-Control: no-cache` and `Connection: close`. Each stored event is emitted once in ascending sequence order as:

```text
id: <seq>
event: task_event
data: {"contract_version":2,"cursor":"<signed cursor at seq>","event":{<event envelope>}}

```

The `data` object has exactly the keys `contract_version`, `cursor` and `event`. `event` has exactly the eight stored envelope keys `seq`, `project_id`, `task_id`, `type`, `payload`, `state_version`, `created_at`, `schema_version`. The server never adds reasoning/thinking keys or synthesizes event content; `payload` is the stored redacted payload.

Semantics:

- Without a cursor, retained events are replayed from sequence `0`; with a cursor, only events with `seq > cursor.seq` are replayed, ascending, with no duplicates and no gaps.
- After the replay chunk the stream follows the stored event stream: newly stored events for the same project/task are emitted once, in sequence order. A reconnect carrying the last received `cursor` therefore resumes without duplicates or gaps.
- If the retention floor advances beyond `last sent seq + 1` while the stream is open, the server emits `event: resync\ndata: {"contract_version":2,"error":"resync_required","min_seq":<floor>}` and closes the stream; it never silently skips events. The resync frame has exactly the keys `contract_version`, `error`, `min_seq` and passes the same fail-closed redaction and exact-key checks as an event frame.
- A task, retention floor, maximum sequence and event selection are read from one SQLite read snapshot, so a concurrent prune cannot move the floor between statements and silently skip events. The floor minus one is the last known position: a cursor at `min_seq - 1` resumes cleanly (an empty replay when every remaining row was pruned) while a cursor above `min_seq - 1` is a future cursor (`invalid_cursor`).
- Non-monotonic or duplicate delivery from the data source closes the stream fail-closed without emitting the offending frame.
- Session revocation/expiry or server shutdown closes the stream. The stream handler checks session validity on every poll cycle; bounded poll interval is 20 ms. Client disconnect is noticed on the next write failure; an idle abandoned stream ends on session expiry (the enrollment session lifetime is 3600 s), revocation or shutdown. Explicit disconnect probing, per-stream accounting and stream caps are carried forward.

## Write routes (contract version 2)

On a server started with a durable product data source (`start_server_with_product_data` or `start_server_with_product_api`) the routed write paths reach the product write handlers; a server without a control source answers `503 {"error":"source_unavailable"}` on every write route and never falls back to the in-memory fixture control route. The in-memory fixture server started with `start_server` keeps its fixture `/control` route and has no product write routes. A `product_read_only` instance rejects every non-GET route with `403 {"error":"route_not_allowed"}` before routing. Every write route requires an active `owner` session (`403 {"error":"owner_required"}` otherwise) and a successful `/api/v1/auth/reauth` within `REAUTH_WINDOW_SECONDS = 120` (`403 {"error":"fresh_reauth_required"}`, audit reason `fresh_reauth_required`, checked before body parsing or any storage call). The inherited Origin/`X-CSRF-Token` check applies to every non-GET request and the inherited project-scope denial (`403 {"error":"project not allowed"}`) applies unchanged. A non-empty query string, malformed JSON, unknown/forged fields, an invalid task id token (body or control path) or an unsupported action return `400 {"error":"invalid_body"}` (audit reason `invalid_body`). A storage failure or a missing control source returns `503 {"error":"source_unavailable"}`. Task ids are tokens `[A-Za-z0-9_-]` of 1..=64 bytes; `expected_version` is `1..=1_000_000` and is never inferred from the task row.

### `POST /api/v1/projects/{project}/tasks`

Body exact key: `task_id`. Creates a queued task and its `task_created` event through the storage task-creation path and returns `201` with body keys `contract_version` (`2`) and `task` (the same nine-key summary shape as the read routes: `queued`, `step` 0, `version` 1). An existing task id returns `409 {"error":"task_already_exists"}` without revealing the task's project.

### `POST /api/v1/projects/{project}/tasks/{task}/control`

Body exact keys: `action` (`stop`, `cancel` or `resume`) and `expected_version`. Routes through the trusted-host storage control APIs (`Database::stop_task`, `Database::cancel_task`, `Database::resume_task`) and returns `200` with body keys `contract_version` (`2`) and `task` (the updated nine-key summary). Fixed labels: unknown or foreign-project task → `404 {"error":"not_found"}` (indistinguishable, no existence oracle); stale `expected_version` → `409 {"error":"version_conflict"}`; a status that cannot take the requested transition → `409 {"error":"invalid_transition"}`; resuming without a retained checkpoint → `409 {"error":"missing_checkpoint"}`; a trusted-host guard refusal (loop, stagnation, emergency stop or quota wait not due) → `409 {"error":"control_blocked"}`, leaving the stored task unchanged.

Pause is not exposed in contract version 2: the trusted-host pause API requires a runner-supplied safe-point checkpoint draft, so the pause route stays carried forward. Approval inbox/decision, steering and emergency-stop/release routes are also carried forward.

## Redaction and audit boundary

- Stored event payloads are redacted at persistence by the storage boundary. The stream additionally runs the configured `Redactor` over every outgoing event envelope, event frame and `event: resync` frame and fails closed: a redaction error, or redaction changing any envelope identity field (`seq`, `project_id`, `task_id`, `type`, `state_version`, `created_at`, `schema_version`), the frame wrapper or the resync frame, closes the stream without emitting that frame. Only payload free text may become `[REDACTED]`.
- Exact key sets are re-checked after redaction.
- Denied product requests, write-route denials and stream closures are recorded in the audit log as metadata only (`BlockedAction` or `SessionRevoked`, with outcome `denied` for rejected requests and `stream_closed` for closed streams, and fixed reason labels `invalid_query`, `invalid_cursor`, `cursor_binding_mismatch`, `resync_required`, `not_found`, `invalid_body`, `task_already_exists`, `version_conflict`, `invalid_transition`, `missing_checkpoint`, `control_blocked`, `fresh_reauth_required`, `owner_required`, `redaction_failed`, `non_monotonic_stream`, `duplicate_stream_event`, `source_unavailable`, `write_failed`, `session_inactive`, `shutdown`); event payload content and secrets are never recorded. Allowed task submission and control requests are audited as `RemoteSession` with outcome `allowed` and fixed `action`/`task_id` metadata only. Write responses contain only the nine-key task summary and never checkpoint payloads, credentials, canaries or hidden reasoning.

## Service exposure (WP05, ADR 0093)

The WP05 headless service optionally serves this same read API over an explicit plain-HTTP loopback WP02 remote boundary (`synapbench serve --api-addr ... --api-allowed-origin ... --api-audit-db ... --api-enrollment-token-file ... --api-owner-reauth-file ...`; [runner contract](runner-contracts.md) version 4). Its sessions are enrolled with the configured one-time token and receive `allowed_projects = [--project]` through `RemoteConfig::allowed_projects`; the instance runs with `RemoteConfig::product_read_only = true`, so only `GET /health`, one-time enrollment and the three read-only product API `GET` routes are reachable; every other authenticated route (reauth, session revocation, admin enrollment issuance, interactive grants, task control and any other path) returns `403 {"error":"route_not_allowed"}` and is audited as a blocked action with reason `route_not_allowed`. The loop writes through the orchestrator connection and the stream reads through a second SQLite product-data connection on the same database. `PRODUCT_API_CONTRACT_VERSION = 2`, the read routes, the response and frame key sets, error labels and cursor semantics are unchanged from version 1; the write routes are not reachable on a `product_read_only` instance.

## Boundary kept

The existing in-memory `publish_event` fixture source and its stream behaviour remain unchanged when no durable product data source is configured; the durable read routes activate when the server starts with `start_server_with_product_data` or `start_server_with_product_api`; on those servers the write paths belong to the product write handlers, which fail closed with `503 {"error":"source_unavailable"}` when no `ProductControlSource` is attached. The in-memory fixture server started with `start_server` keeps its fixture `/control` route unchanged. There is no schema change: the read binding maps the existing `Database::list_tasks`, `Database::get_task` and `Database::replay` read paths (including `retention_floor` and `FutureCursor` checks), and `StorageProductControl` maps `Database::create_task`, `Database::stop_task`, `Database::cancel_task` and `Database::resume_task` over a second SQLite connection with the injected clock and redactor.

Carried forward, not claimed by version 2: the pause route with a runner-supplied safe-point checkpoint, approval inbox/decision, steering and model/effort scope, emergency stop/release, `synapbench serve` write-route wiring and CLI flags, WP12 shell live binding and reconnect UX, context monitor/provider-limit/subagent/management views, analytics dashboards (WP10), shared TypeScript API/event types (Round 14 Q219), live second-device MVP demonstration, packed installers and Gate D.

## Proven by

Local fixture tests in `crates/synapbench-security/src/remote.rs` (`product_api_tests`, including the configured and empty `allowed_projects` scope and the read-only `route_not_allowed` surface) and the real-process service tests in `crates/synapbench-cli/tests/service_product_api.rs` (authenticated reads, gated live streaming, cursor replay, read-only route denials, seeded project-B canary absence, secret handling, fail-closed validation, bind and audit-startup failures): bounded task listing (bounded SQL page, truncation, deterministic order), detail and missing/foreign-task handling, project/anonymous/query rejection with the documented JSON denial body, replay and reconnect without duplicates or gaps, second-client ordering, live follow of newly stored events, bad cursor labels (tampered, malformed, unsupported version, future, cross-project, cross-task), pre-stream and in-stream resync, floor-minus-one resume after a partial and a full prune, session-revocation and session-expiry stream close, revoked-session denial on product routes, missing-cursor-secret `source_unavailable` 503, outgoing canary redaction, fail-closed identity and frame-wrapper/redaction failures, non-monotonic and duplicate delivery fail-closed, existing fixture-source behaviour unchanged, and the version 2 write routes: freshly reauthenticated owner task submission (owner role and fresh reauthentication checked before body parsing; malformed-body stale-reauth ordering) (`201` exact response keys, queued task/event, duplicate `task_already_exists`, invalid body/query/token/forged fields `invalid_body`, stale reauthentication, unauthorized project and `product_read_only` denials without writes, audit reasons only) and task controls (`stop`, `cancel`, `resume` through storage with exact response keys and stored status/version/event checks, `version_conflict`, `invalid_transition`, `missing_checkpoint`, `control_blocked` under an active emergency stop, indistinguishable unknown/foreign `not_found`, unsupported actions, malformed bodies and invalid control-path task tokens, the product-data server without a control source answering `503 source_unavailable` on both write routes without falling back to the fixture route, audit entries carrying only the fixed `action`/`task_id` metadata, and a stored-checkpoint canary absent from control responses and audit storage while present in the stored database as positive control).
