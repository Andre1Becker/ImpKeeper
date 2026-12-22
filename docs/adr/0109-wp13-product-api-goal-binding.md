# ADR 0109 — WP13 product API goal binding on task submission

- Status: accepted 2026-12-22 under the standing owner approval after implementation CI [51088590464](https://github.com/Andre1Becker/SynapBench/actions/runs/51088590464) passed on `40e5bf9`
- Decision scope: the product API task-submission route and control source (`crates/synapbench-security/src/product_api.rs`, `crates/synapbench-security/src/remote.rs`), the atomic storage goal-binding task creation (`crates/synapbench-storage/src/db.rs`), the product API contract version constant (`PRODUCT_API_CONTRACT_VERSION = 5`), the [product API contract](../contracts/product-api-contracts.md) version 5, the [interface contract](../contracts/interface-contracts.md) version 16 live-client mirror (`ui/packages/design-system/src/live.ts`, `ui/packages/design-system/src/events.ts` and the regenerated Rust golden) and the storage, product API fixture and real-process service tests; `API_SCHEMA_VERSION = 1`, `CURSOR_VERSION = 1`, `DB_SCHEMA_VERSION = 32`, `ORCHESTRATOR_CONTRACT_VERSION = 37` and `RUNNER_CONTRACT_VERSION = 12` unchanged

## Context

The WP05 write-capable service exposure (ADR 0108) made the accepted product API write routes reachable from `synapbench serve --api-write`, but an API-submitted task carried only its `task_id`: the task was created `queued` at version 1 without a retained goal or checkpoint, so the service discovery reported a non-fatal `busy` tick with reason `goal_missing` and nothing executed it (a goal-less queue head also blocked later tasks). The WP05 brief result, the product API contract version-4 carried-forward list and the runner contract fail-closed service surfaces all named goal binding on submission as the immediate next slice, and the accepted service discovery already resolves the candidate goal from the latest retained checkpoint (`state.goal`) and passes it to the unchanged runner.

## Decision

- `POST /api/v1/projects/{project}/tasks` accepts an optional `goal` next to `task_id`: exact allowed keys `task_id` (required, unchanged token rule `[A-Za-z0-9_-]` 1..=64 bytes) and `goal` (optional, 1..=512 non-control characters mirroring the runner `MAX_GOAL_CHARS = 512`). An explicit JSON `null`, an empty, over-long or control-character goal, unknown or extra keys and a non-empty query return `400 {"error":"invalid_body"}` with no task or checkpoint written. A body with only `task_id` keeps the version-4 goal-less behaviour.
- With `goal`, the trusted-host storage path `Database::create_task_with_goal` creates the task and a retained initial step-0 checkpoint in one immediate SQLite transaction: `create_task_tx` stores the task, its first attempt and the `task_created` event at state_version 1, then `save_checkpoint_tx` writes the canonical minimal state (`step: 0`, `goal`, empty lists, zero usage, `next_step: "execute the bound goal"`, `schema_version: 1`) with a `checkpoint_saved` event at state_version 2; the response reports the task at `queued`, step 0, version 2. A goal the configured redactor would change fails closed (`goal_redaction`, mapped to `400 invalid_body`) before any write, so a secret-shaped goal is never stored silently redacted. The goal text appears in no response body, event payload or audit metadata (the allowed-submission audit keeps the fixed `task_id`/`action` metadata).
- The service and runner code stay unchanged: the existing discovery resolves `state.goal` from the latest retained checkpoint and the existing runner claims and executes the task, writing its own step-1/step-2/step-3 checkpoints over the retained binding. In `synapbench serve --api-write` a goal-bearing submission is executed by the next tick through the fixture provider route to completion; a goal-less submission keeps `busy`/`goal_missing`.
- The product API contract bumps to version 5 (`PRODUCT_API_CONTRACT_VERSION = 5`), and the WP12 live client mirrors the version (`LIVE_PRODUCT_API_CONTRACT_VERSION = 5`, `UI_CONTRACT_VERSION = 16`, regenerated Rust golden, unchanged request body `{"task_id": ...}`).

## Consequences

- An API submission can bind its goal at creation; the task is executable without a service seed, and the goal-less queue-head block is avoidable through the same route.
- The task version after a goal-bearing submission is 2 (version 1 plus the goal checkpoint) and the task carries a step-0 checkpoint; list, detail, stream and control clients see that version and the extra checkpoint history entry.
- The credential and authority boundary is unchanged: the same owner role, fresh reauthentication within 120 s, Origin/CSRF check, project scope, metadata-only audit and fail-closed redaction apply; the goal adds no authority.
- The live client still submits only `task_id`; composer goal wiring and free-text submission are carried forward.
- Residual risks: the goal is stored in the checkpoint state JSON and only preserved by the fail-closed refusal for redactor-matching values; the storage layer duplicates the minimal checkpoint state field set instead of reusing the orchestrator `CheckpointDraft` (a future checkpoint schema change must update both); the goal-bound task runs through the existing runner with its default tool and report settings.

## Alternatives rejected

- Required `goal` in the version-5 body: it would break the accepted WP12 composer, which sends only `task_id`, and change the accepted interface-contract request shape in the same slice; the optional goal keeps both clients compatible.
- A separate goal-binding route on an existing task: two requests for one submission and a second versioned route for little benefit; the carried-forward item names goal binding on submission.
- Storing the goal on a new `tasks.goal` column: a schema bump and migration for a value the accepted service discovery already reads from the retained checkpoint.
- Silently storing a redacted goal: the runner would receive `[REDACTED]` as the task objective, so a redactor-matching goal fails closed instead.
- Bumping the runner contract version: no service or runner code changes; only the product API wire contract and the live-client mirror change.

## Follow-ups

A required task goal and composer goal wiring/free-text submission (WP12), the pause route with a runner-supplied safe-point checkpoint, model/effort scope, the emergency-stop read/report route, a shared/durable approval source for the service, TLS/LAN service exposure and second-device runbook, live browser evidence against a write-capable service, WP12 live binding completion, management views, WP10 analytics, the live second-device MVP demonstration, WP05/WP13/WP12 closure and Gates C/D remain open.
