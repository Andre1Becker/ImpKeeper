# ADR 0025 — Record steering invalidations and revalidate authority against WP02 stores

- Status: accepted (WP05 second slice, 2026-12-17)
- Context: [ADR 0024](0024-wp05-persistent-queue-and-lease-boundary.md) left steering invalidation, automatic `waiting` revalidation and WP02 approval/grant/credential integration open. Rewriting checkpoint history on steering would destroy audit evidence, while trusting caller booleans for authority would let stale or model-supplied facts grant continuation.

## Decision

- Add migration `0005_steering.sql` (`DB_SCHEMA_VERSION = 5`, `ORCHESTRATOR_CONTRACT_VERSION = 2`) with `tasks.steering_version` and an append-only `task_steering` table recording `from_step`, invalidated steps/approvals and an optional redacted note.
- Append steering as a versioned transaction (`task_steered` event, task/steering version + 1) that never rewrites checkpoints or checkpoint history; only listed affected steps and approvals are invalidated, and existing listed approvals are withdrawn from the WP02 `ApprovalStore` when it is supplied. Recovery also treats all steering-listed approval ids as `approval_invalidated`.
- Separate trusted scheduling facts (`TaskRevalidation`: deadline, budget, provider, dependency) from authority references (`TaskAuthorityRefs`: approval ids, grant ids, optional credential id). Recovery evaluates authority live against the WP02 `ApprovalStore` and `Broker` grant list, verifies approval project/task scope and expiry before status labels, and reads credential availability through a new read-only `Broker::credential_state`/`Vault::credential_probe` that mirrors session, timed-expiry, named-scope and existence checks without decrypting, consuming grants or changing vault state. Missing checks or missing authority refs fail closed with fixed reasons.
- Evaluate all trusted facts and authority checks before journal reconciliation or any retry dispatch, so a blocked task can never cause an external effect retry.
- Let recovery treat due `waiting` tasks with `resume_policy = auto` as revalidation candidates only: clear checks and authority requeue to `queued` with `task_status_changed` reason `waiting_resumed` only when a retained checkpoint exists; manual or not-due tasks stay `waiting`. A timer triggers revalidation, never permission.

## Consequences

- Steering produces reproducible local evidence that only affected steps/approvals are invalidated while unaffected checkpoints and approvals remain usable, and waiting tasks revalidate against real WP02 stores (expired/pending approvals, revoked grants, missing/locked credentials, due/manual/not-due/checkpoint cases).
- Steering commits the database record before withdrawing existing approvals; the steering record keeps recovery fail-closed if a withdrawal does not happen (documented cross-store limitation, no distributed transaction).
- Authority references stay caller-supplied and are never stored in checkpoints; WP04 runtime dispatch paths must still consult steering invalidations through authority revalidation in a later integration slice.
- Delegation, scheduler/triggers, loop detection, durable competing-write conflicts, persistent emergency stop and the WP06/WP07 handover remain open before gate C.
