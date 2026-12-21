# ADR 0097 — WP13 product API task submission and task control routes

- Status: accepted under the standing owner approval after implementation CI [50918620533](https://github.com/Andre1Becker/SynapBench/actions/runs/50918620533) passed on `c78df09`; independently reviewed and locally verified
- Decision scope: the WP02 remote boundary product API write routes (`POST /api/v1/projects/{project}/tasks`, `POST /api/v1/projects/{project}/tasks/{task}/control`), `synapbench_security::product_api` control types (`ProductControlSource`, `ProductControlAction`, `ProductControlError`, `StorageProductControl`) and the new `start_server_with_product_api` entry point; [product API contract](../contracts/product-api-contracts.md) version 2 (`PRODUCT_API_CONTRACT_VERSION = 2`); `API_SCHEMA_VERSION = 1`, schema 32, runner contract 7 and cursor version 1 unchanged

## Context

The accepted product API (contract version 1, ADR 0081) exposed only read-only durable task list/detail and the stored-event stream. [MVP task list](../mvp-task-list.md) item 7 ("WP13 write/control routes") asks for task submit, pause/resume/stop/cancel, approvals, steering and emergency stop/release over the WP02 authority boundary with fresh reauthentication. The only existing remote `/control` route is an in-memory fixture that increments a counter and never touches durable task state, and the WP05 service exposure (ADR 0093) starts the read-only product surface.

## Decision

- Bump the product API contract to version 2 and add two write routes for servers started with a durable control source: `POST /api/v1/projects/{project}/tasks` with body exact key `task_id` creates a queued task and its `task_created` event through `Database::create_task` and returns `201 {"contract_version":2,"task":{<nine-key summary>}}`; `POST /api/v1/projects/{project}/tasks/{task}/control` with body exact keys `action` (`stop`, `cancel` or `resume`) and `expected_version` (`1..=1_000_000`) routes through `Database::stop_task`, `Database::cancel_task` and `Database::resume_task` and returns `200` with the updated nine-key summary.
- Every write route requires an active `owner` session and a successful `/api/v1/auth/reauth` within `REAUTH_WINDOW_SECONDS = 120`. The inherited Origin/`X-CSRF-Token` check, the inherited project-scope denial, the `product_read_only` `route_not_allowed` surface, redaction and audit boundaries apply unchanged. The expected version is carried by the request and never inferred from the task row.
- Fixed labels: `invalid_body` (400; malformed/forged body, non-empty query string, invalid task id token in the body or control path, unsupported action or out-of-range version), `task_already_exists` (409), `fresh_reauth_required` (403), `owner_required` (403), `not_found` (404; unknown and foreign-project tasks indistinguishable), `version_conflict` (409), `invalid_transition` (409), `missing_checkpoint` (409), `control_blocked` (409 for loop, stagnation, emergency-stop or quota-wait guard refusals) and `source_unavailable` (503).
- Add `ProductControlSource`, `ProductControlAction`, `ProductControlError` and `StorageProductControl` (a second SQLite connection over the existing storage control methods with the injected clock and redactor) in `synapbench_security::product_api`; attach the control source through the new `start_server_with_product_api` entry point. `start_server` and `start_server_with_product_data` keep their signatures and read/stream behaviour with no control source (a durable product-data server answers `503 source_unavailable` on the write routes and never falls back to the fixture control route), the in-memory fixture server started with `start_server` keeps its fixture `/control` route unchanged, and `synapbench serve` keeps its read-only service surface.
- Allowed task submission and controls are audited as `RemoteSession` with outcome `allowed` and fixed `action`/`task_id` metadata only; every denial is audited as `BlockedAction` with its fixed reason label. Responses contain only the nine-key task summary and never checkpoint payloads, credentials, canaries or hidden reasoning.

## Consequences

- A reauthenticated owner device can submit a durable task and stop, cancel or resume it over the WP02 boundary without UI or service wiring in place; the read-only server and fixture control route remain unchanged when no control source is attached.
- Product API read responses and SSE frames now report `contract_version: 2`; the read resource shapes, key sets, cursor format and error labels are unchanged, with no schema migration or new event type.
- Pause stays unavailable over the API until the runner exposes a safe-point checkpoint request; approval inbox/decision, steering, emergency stop/release and `synapbench serve` write wiring remain carried forward.

## Alternatives rejected

- Deriving `expected_version` from the task row: hides lost updates and violates optimistic concurrency.
- Accepting a client-supplied checkpoint for pause: lets a remote client fabricate checkpoint state; the trusted-host pause API requires a runner-supplied safe-point draft.
- Exposing pause as a checkpoint-free transition: the storage pause path commits checkpoint, event and transition atomically and no safe-point-free pause exists.
- Returning distinct labels for unknown versus foreign-project tasks: would create a cross-project existence oracle; both return `404 not_found`.
- Rewiring `synapbench serve` in this slice: the service exposure keeps its read-only surface here and write wiring is carried forward.
- Adding a new crate or migration for the control source: the existing storage control APIs and a second SQLite connection suffice.

## Follow-ups

Pause with a runner-supplied safe-point checkpoint, approval inbox and decision, steering and model/effort scope, emergency stop and release, `synapbench serve` write wiring and CLI flags, WP12 live binding and reconnect UX, context monitor/provider limits/subagent status, management views, WP10 analytics, shared TypeScript API/event types, live second-device MVP demonstration, WP13 closure and Gate D remain open.
