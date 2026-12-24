# ADR 0140 — WP05 runner dispatch-authority safe points between phases

- Status: implemented 2026-12-24 under the standing owner approval; local gate evidence and independent review recorded in the [WP05 brief](../packages/WP05-orchestrator.md#next-slice--runner-dispatch-authority-safe-points-steering-invalidation-and-emergency-stop); remote CI pending
- Decision scope: runner safe-point checks in `crates/synapbench-orchestrator/src/runner.rs`, the optional `DispatchControls::continuation_gate` hook in `crates/synapbench-runtime/src/lib.rs`, runner contract 22 and focused fixtures; no new event type, route, migration, schema, crate or dependency

## Context

The orchestrator contract records that steering invalidates only the listed steps and approvals and that the persistent emergency stop blocks new work, while the runner contract's carried-forward list names the missing WP04↔WP05 integration: the headless runner did not consult durable steering invalidations for the steps and approvals it relies on, and a stop activated after the claim could still allow a continuation provider turn or completion. The runner also had no seam between the confirmed report read and the continuation provider turn beyond the report-read hook, whose fail-closed failure happens before the receipt is confirmed.

## Decision

- Add one shared read-only safe-point check with fixed precedence: durable emergency-stop task gate first (`emergency_stop_active`/`emergency_stop_not_released`), then steering invalidated approvals matching the runner's bound `read_test_report` approval (`approval_invalidated`), then invalidated checkpoint steps the safe point relies on or produces (`steering_invalidated`). It writes nothing and calls no provider or tool.
- Check at these safe points: fresh before the initial goal checkpoint and again after approval resolution or reuse before the first provider turn; at the dispatch gate before the lease heartbeat, payload redaction check and journal preparation; at a new pre-continuation gate after the `report_read` hook and before the continuation provider turn (steps 2–3); in `run_continue` before its provider turn (stop and steps 2–3); and in `finalize_from_checkpoint` before completion (steps 2–3 only, because finish/fail settlement stays available to record observed state under an active stop).
- Add `DispatchControls::continuation_gate: Option<ContinuationGate<'a>>` to the runtime, invoked once after the report-read hook and before the continuation provider turn; `Ok(())` appends `continuation_gate_allowed`, and `Err(label)` ends the run as `Outcome::HookFailed` with that fixed denial label and no continuation provider turn.
- Refusals block the task with the fixed label and release the lease: steering refusals through the lease-fenced `block_delegation_parent` path pairing the refreshed current task version with the claim's lease and attempt, and stop refusals through the stop-allowed `block_task` path with the observed version. Prior checkpoints, journal rows, events and confirmed receipts are retained; the outcome reports `failed`, status `blocked`, the fixed reason, the blocked task version and the retained journal state. `StorageError::Emergency(label)` maps to its fixed label in runner error labels.
- Keep the pre-continuation gate failure on an unconfirmed effect on the accepted hook-failure path; only a confirmed effect is blocked by the continuation gate. Check step 2–3 steering invalidations again immediately before completion in the fresh and `run_continue` paths so a steering record during the continuation provider turn blocks completion while retaining the confirmed receipt and step-2 checkpoint; emergency-stop activation during that turn remains stop-safe.

## Consequences

- A steering record or emergency stop that lands after the claim or after the confirmed report read now stops the task at the next safe point before a provider turn, tool dispatch or completion, with the label visible in the blocked task, replay events and runner outcome. Evidence and confirmed effects survive the block and stay inspectable. Steering invalidations are sticky: an explicit operator resume or retry of a task blocked by `steering_invalidated` or `approval_invalidated` reaches the same safe point and blocks again, because this slice adds no automatic invalidation clearing; proceeding requires a new task or a future explicit invalidation-resolution slice. A narrow concurrent version or emergency transition between the read-only safe point and the block/mutation transaction fails closed with the storage error label.
- The stop/steering checks are read-only point-in-time safe points and do not cancel an in-flight provider request or tool call; cancellation mid-call remains out of scope, as does lease-fenced continuation dispatch and quota-wait mutation (the next carried-forward slice).
- No schema, event type, route, product API, UI or CLI surface changes; outcome, tick, summary and ready line report `contract_version = 22`.

## Alternatives rejected

- Treating the invalidation record as consumable after one safe-point refusal: the append-only steering contract has no invalidation-resolution API, so silently clearing or skipping a recorded invalidation would erase the operator's steering intent.
- Blocking completion under an active emergency stop: the accepted stop contract keeps finish/fail settlement available to record observed state, so completion only consults steering invalidations.

- Blocking completion under an active emergency stop: the accepted stop contract keeps finish/fail settlement available to record observed state, so finalization only consults steering invalidations.
- Checking only the approval store's withdrawal state: single-task invocations without a shared store do not withdraw approvals from the durable steering record, so the runner must consult the stored invalidation list directly.
- Reusing the report-read hook to deny continuation after confirmation: its documented failure path writes nothing further and cannot record a confirmed receipt, so a separate pre-continuation gate hook keeps both documented behaviours exact.
