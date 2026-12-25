# ADR 0158 — WP13 pause at the retained checkpoint from the live UI

- Status: proposed 2026-12-25 under the standing owner approval.
- Decision scope: the checkpoint-less `pause` form of the task control route ([product API contract](../contracts/product-api-contracts.md) version 14), the live `Pause task` control ([interface contract](../contracts/interface-contracts.md) version 38) and the runner behaviour when a control releases its claim ([runner contract](../contracts/runner-contracts.md) version 30). No migration, event type or dependency; `ORCHESTRATOR_CONTRACT_VERSION` stays 40.

## Context

The control route accepts `pause` only with a runner-supplied checkpoint draft. A browser cannot produce one, so the live UI offered no pause.

A control can land while the service runs the task. The API writes through its own database connection; the runner learns of it at its next lease-fenced step. Two problems follow. A runner step that no longer matched the task state (`finish` or `wait` after the lease was removed) was returned as an error, and an error tick ends the service loop. A pause during a `dispatched` tool effect would keep the runner from recording the receipt, so the effect would end in reconciliation.

## Decision

- `action: "pause"` without a `checkpoint` key pauses at the retained checkpoint. One immediate transaction checks the expected version, that a checkpoint exists (`missing_checkpoint`), that the status is pausable (`invalid_transition`) and that no journal effect of the task is `dispatched` (`control_blocked`), then removes the lease and records the status event. It writes no checkpoint and no step.
- The body with `checkpoint` is unchanged. An explicit `null` stays `invalid_body`.
- The dispatched-effect refusal applies only to the new form. The owner can repeat the request once the effect is recorded.
- When a runner step is refused as `invalid_transition` and the invocation no longer holds its lease, the runner returns an ordinary `failed` outcome with the current status, and the service keeps running. This covers pause, stop and cancel.
- The live UI offers `Pause task` only for a pausable status, with the same reauthentication and confirmation as the other controls.

## Consequences

- An in-flight provider call is not cancelled. Its result is discarded, and a resume asks the provider again, which can cost tokens twice.
- A confirmed tool effect is not repeated: resume continues from the step-2 checkpoint.
- Work after the retained checkpoint that was not saved is not captured.
- The claim check and each provider or tool step are separate transactions. A control that lands between them can still be followed by that one step. A dispatch in that window leaves a `dispatched` row, which resume turns into reconciliation instead of a repeat.
- A `dispatched` row left behind by an earlier attempt keeps refusing this form for that task.

## Rejected alternatives

- Letting the browser invent a checkpoint: it would record progress nobody verified.
- Pausing during a `dispatched` effect: safe against repeats, but it forces reconciliation for a pause.
- Cancelling the provider call: carried forward; it needs a cancellation channel between API and runner.
