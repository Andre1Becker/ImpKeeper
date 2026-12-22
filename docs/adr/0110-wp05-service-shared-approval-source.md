# ADR 0110 — WP05 shared approval source for the write-capable service

- Status: accepted under the standing owner approval after implementation CI [51097395780](https://github.com/Andre1Becker/SynapBench/actions/runs/51097395780) passed on `9d4ac4f`; independently reviewed (findings applied) and locally verified
- Decision scope: the shared process-local `ApprovalStore` wiring of `synapbench serve --api-write` (`crates/synapbench-cli/src/serve.rs`, `crates/synapbench-orchestrator/src/service.rs`, `crates/synapbench-orchestrator/src/runner.rs`), the `ApprovalStore::resolve_or_submit` scope-reuse method (`crates/synapbench-security/src/approvals.rs`), [runner contract](../contracts/runner-contracts.md) version 13 (`RUNNER_CONTRACT_VERSION = 13`) and the orchestrator/CLI service tests; product API contract version 5, `API_SCHEMA_VERSION = 1`, `CURSOR_VERSION = 1`, orchestrator contract 37 and schema 32 unchanged

## Context

The write-capable service ([ADR 0108](0108-wp05-service-write-api.md)) exposed the accepted product API write/control routes behind `synapbench serve --api-write`, but its approval inbox and decision routes answered `503 {"error":"source_unavailable"}` because the runner bound its one-time `read_test_report` approval scope in a fresh per-invocation in-memory `ApprovalStore`. No owner decision taken through the product API could reach the runner, and every resume of an approval-waiting task would submit a new pending request in a throw-context store. The approval waiting state (`approval`, manual resume) is part of the MVP recovery scenario's approved read-only tool call, so the service needs one approval store shared by both sides.

## Decision

- With `--api-write`, `synapbench serve` creates one process-local `ApprovalStore` over the same `SystemClock` (`ArcClock` adapter) and passes it both to the service loop through a new optional `ServeRequest` shared approvals field (forwarded unchanged to every tick's runner invocation) and to the WP02 product-API approval source (`ApprovalStoreSource::new(Arc::clone(&store))`) passed to `start_server_with_product_api`. The approval inbox and decision routes are therefore served on a write-enabled instance with the accepted product API version 5 JSON shapes, authority checks, audit entries and fail-closed redaction; read-only/non-API `serve` invocations and durable product servers without an approval source keep their accepted behaviour (`route_not_allowed` / `503 source_unavailable`).
- Add `ApprovalStore::resolve_or_submit(scope, expires_at, one_time)`: it returns the most recently created approval (highest id) whose scope hash equals the presented scope hash, whatever its status, and submits a new pending request only when none exists; `ApprovalStore::submit` is unchanged. `ApprovalStore` gains a `Debug` implementation for the optional reference field.
- Add `run_next_task_with_approvals(orch, request, job, clock, redactor, approvals)` and keep `run_next_task` delegating with `None`. In the fresh phase the runner resolves its exact `read_test_report` approval scope through `resolve_or_submit` instead of `submit`; `approve_read` approves the resolved record only while it is pending. A pending record yields the accepted waiting state (`approval`, manual resume); an approved record is consumed one time at revalidation and the report read is dispatched once; a denied, invalidated, expired or consumed record fails the run with the fixed label (`approval_invalid`/`approval_consumed`) and creates no new pending approval. An invocation without a shared store keeps the per-invocation in-memory store.
- Keep approval persistence across restart with the accepted in-memory store: after a process restart the shared store is empty and a resume submits a new pending request. No new route, JSON field, event type, migration, crate or dependency is added; the ready line reports `contract_version` `13`.

## Consequences

- An API-submitted goal-bearing task can now wait for approval, be decided on the exact scope hash through the authenticated owner routes, and complete on the accepted control `resume` path with one report read and one consumed approval, without the service resubmitting or reusing a stale decision.
- An owner denial is terminal for the run on resume (`approval_invalid`, zero dispatch) instead of silently re-asking; a pending record survives repeated resumes within the same process because the same approval id is reused.
- The approval store is shared across threads by its internal `Mutex`; the loop and the remote boundary share only that store and the SQLite database, and the accepted authority/audit/redaction boundaries stay unchanged.
- Residual risks recorded: approval records are process-local and lost on restart (a waiting task keeps waiting and a later resume re-submits pending); a resumed invocation repeats the first provider turn before the approval gate (no report read is repeated); pending records are never garbage-collected within a long-lived process; the shared store only exists when `--api-write` is set.

## Alternatives rejected

- Passing a durable/on-disk approval store: changes the accepted WP02 in-memory `ApprovalStore` boundary and persistence semantics, and Round 12 waiting tasks already stay waiting across restart; carried forward as its own slice.
- Letting the runner submit a new pending approval on every resume and matching by scope only on decision: the inbox would collect duplicates, and approving an earlier record would leave a later pending record unresolved.
- Sharing only a lookup hook that returns an owner decision without reusing the record: the one-time consumption guarantee (`reused`/`consumed` exactly once under the store mutex) would move out of `ApprovalStore` and duplicate its authority semantics.
- Wiring the shared store for every `serve` invocation: without `--api-write` there is no approval route to decide a request, so the shared store would only add unused state; the default read-only and non-API paths stay unchanged.

## Follow-ups

Approval persistence across restart, a required task goal and composer goal wiring/free-text submission, the pause route with a runner-supplied safe-point checkpoint, model/effort scope, the emergency-stop read/report route, TLS/LAN service exposure and second-device runbook, live browser evidence against a write-capable service, WP12 live binding completion, management views, WP10 analytics, the live second-device MVP demonstration, WP05/WP13/WP12 closure and Gates C/D remain open.
