# ADR 0158 — WP13 pause at the retained checkpoint from the live UI

- Status: accepted 2026-12-25 under the standing owner approval with local fixture/gate evidence and passing implementation CI run [51841726516](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51841726516) on `86ae89d` ([result](../packages/evidence/WP13-live-ui-dashboards-slices.md#accepted-slice--pause-in-the-live-ui)).
- Decision scope: the checkpoint-less `pause` form of the task control route ([product API contract](../contracts/product-api-contracts.md) version 14), the live `Pause task` control ([interface contract](../contracts/interface-contracts.md) version 38) and the runner behaviour when a control releases its claim ([runner contract](../contracts/runner-contracts.md) version 30). No migration, event type or dependency; `ORCHESTRATOR_CONTRACT_VERSION` stays 40; the storage rules below are recorded in the [orchestrator contract](../contracts/orchestrator-contracts.md).

## Context

The control route accepts `pause` only with a runner-supplied checkpoint draft. A browser cannot produce one, so the live UI offered no pause.

A control can land while the service runs the task. The API writes through its own database connection; the runner learns of it at its next lease-fenced step. Two problems follow. A runner step that no longer matched the task state (`finish` or `wait` after the lease was removed) was returned as an error, and an error tick ends the service loop. A pause during a `dispatched` tool effect would keep the runner from recording the receipt, so the effect would end in reconciliation.

## Decision

- `action: "pause"` without a `checkpoint` key pauses at the retained checkpoint. One immediate transaction checks the expected version, that a checkpoint exists (`missing_checkpoint`), that the status is pausable (`invalid_transition`) and that no journal effect of the task is `dispatched` (`control_blocked`), then removes the lease and records the status event. It writes no checkpoint and no step.
- The body with `checkpoint` is unchanged. An explicit `null` stays `invalid_body`.
- The dispatched-effect refusal applies only to the new form. The owner can repeat the request once the effect is recorded.
- Pause (both forms) and stop keep `next_eligible_at`, and resume from `paused` or `stopped` refuses a time still in the future (`quota_wait_not_due`, `409 control_blocked` at the API). A pause therefore never lets a resume skip a quota wait or retry delay.
- The runner claims only while its task is still `queued` (`claim_next_task_if_queued`), so a control landing just before the claim cannot make it take the next task.
- When `finish`, `wait`, a fenced failover or a safe-point block is refused and the invocation no longer holds its lease, the runner returns an ordinary `failed` outcome (`lease_lost`) with the current status, and the service keeps running. This covers pause, stop and cancel.
- When the claim was released while a provider call was in flight, the fresh path drops the answer before the runtime sees it. Otherwise the answer would consume the one-time approval and the resumed task would fail as `approval_consumed`. A resumed continuation needs no approval; its next heartbeat refuses the answer (`invalid_transition`).
- The live UI offers `Pause task` only for a pausable status, with the same reauthentication and confirmation as the other controls.

## Consequences

- Superseded by [ADR 0168](0168-wp05-cancel-in-flight-provider-call.md): an in-flight provider call was not cancelled. It is now; a resume still asks the provider again, which can cost tokens twice.
- A confirmed tool effect is not repeated: resume continues from the step-2 checkpoint.
- Work after the retained checkpoint that was not saved is not captured.
- The claim check and each provider or tool step are separate transactions. A control that lands between them can still be followed by that one step. A dispatch in that window leaves a `dispatched` row, which resume turns into reconciliation instead of a repeat.
- A control that lands after the runtime revalidated a one-time approval and before the dispatch gate leaves that approval consumed; the resumed task then fails as `approval_consumed`. It repeats no effect.
- The due-time gate also covers other kept waits, such as a resource retry delay, under the same label. `restart` with changed settings and a provider handover are explicit new work and clear the time.
- A `dispatched` row left behind by an earlier attempt keeps refusing this form for that task.

## Rejected alternatives

- Refusing pause while a wait is not due: the owner could not hold exactly the tasks that sit in a wait.
- Letting resume override the due time: the retry would hit the provider limit early.
- Letting the browser invent a checkpoint: it would record progress nobody verified.
- Pausing during a `dispatched` effect: safe against repeats, but it forces reconciliation for a pause.
- Cancelling the provider call: carried forward; it needs a cancellation channel between API and runner.
