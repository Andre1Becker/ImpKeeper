# ADR 0026 — Verify bounded delegation before worker integration

- Status: accepted for the WP05 local fixture slice (2026-12-17); worker usage is now host-metered and `Claim::Succeeded` no longer carries self-reported usage (partially superseded by [ADR 0031](0031-wp05-worker-budget-deadline-meter.md))

## Context

[Round 5](../round-5-decisions.md) requires bounded specialist delegation and independently checked evidence. Until a worker and durable task attempt share enforceable authority and accounting, wiring a model call to this API would overstate what it guarantees.

## Decision

Use a process-local admission boundary with one shared pool per fixture. A root gets a delegation allowance; nested calls take their allowance out of the parent assignment and inherit its deadline ceiling on an injected monotonic clock. Reserve token and cost allowances before the callback and do not refund a granted reservation, even when expiry prevents dispatch or a callback panics. Limit concurrent children per scope, depth, and expensive callbacks per pool. Release concurrency when the synchronous callback and verification return or unwind. Only typed reference envelopes go to callbacks; trusted host code owns policy resolution, time, verification and execution. Treat reports as claims. Accept success only when every specified criterion has exactly one receipt that a separate host verifier accepts for the exact assignment and criterion.

## Consequences

The fixture proves admission, reported usage validation and evidence resolution; it is not a worker sandbox, cancellation mechanism, trusted provider meter, persistent queue, lease, or restart/replay solution. Durable task/attempt association, authority revalidation at dispatch, checkpoint events, conflict promotion, and worker enforcement remain open. (Later WP05 slices added durable task/attempt association and dispatch authority in ADRs 0027 and 0030, and replaced reported usage with the host-owned worker meter in ADR 0031; the remaining limitation text is historical.) No live calls, credentials, spend or schedules are authorized.
