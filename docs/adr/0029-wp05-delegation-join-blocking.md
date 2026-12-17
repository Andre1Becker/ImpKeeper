# ADR 0029 — Block parent tasks on required delegation joins without settling slots

- Status: accepted for the WP05 local fixture slice (2026-12-17)

## Context

[ADR 0028](0028-wp05-interrupted-delegation-reconciliation.md) lists interrupted delegation slots and lets only a trusted host settle them, but a parent task could still be reclaimed, resumed or claimed while a required child slot remained `started` after its fence was lost, or after a host record settled it `required_failed`. The [WP04/WP05 handover contract](../contracts/handover-contracts.md) requires required failures to propagate while optional failures stay isolated and satisfy joins. Treating a lost fence as success or settling a slot during recovery would fabricate an outcome.

## Decision

Derive a task-level `DelegationJoin` from the existing `list_delegations` view, without storing a new flag or adding a migration. Required slots in `required_failed` produce `RequiredFailed`, taking precedence over any interrupted required slot. Otherwise a required `started` slot whose fence is non-current produces `InterruptedRequired`. Optional interrupted slots and `optional_failed` slots never block the parent; `verified` required slots and `optional_failed` optional slots satisfy the join.

Enforce the join at the durable execution boundaries:

- `claim_next_task` skips queued or due retrying tasks that have a required `started` or `required_failed` slot. Because a claimable task has no lease, any recorded `started` required slot is necessarily interrupted. The guard is applied only when `task_delegations` exists so pre-migration schema-5 claim flows still work.
- Recovery evaluates the join before reclaiming a stale lease, running revalidation or authority checks, or reconciling/replaying the journal. A blocked task is persisted `blocked` with wait reason `delegation_interrupted_required` or `delegation_required_failed`, any stale lease is released by that transition, and the report uses the same reason. No slot state is changed.
- `finish_task` rejects `Completed` while any required slot is not `verified` with the fixed `delegation_join_blocked` label; a failed completion is still allowed.
- `reconcile_delegation` stays ledger-only: it updates only the slot outcome and `finished_at`, changing no task status, version, event, checkpoint, lease or authority. The host must use an explicit control (for example retry or resume) before the parent runs again. A reconciled `required_failed` slot continues to block later attempts because slot identity is per task and slot.

Recovery still handles an already-`uncertain` journal first (persisting `reconciling` with `reconciliation_required`); the delegation join check applies to candidate tasks before any lease reclaim, revalidation, authority check or journal reconciliation/replay.

## Trade-off

An ambiguous required child now stops the parent until the trusted host reconciles it, which is intentionally conservative and keeps the no-automatic-replay/no-automatic-settlement rule intact. Ambiguous optional slots do not block progress and may remain interrupted after the parent completes; they stay listed for explicit later reconciliation. This remains fixture-only task blocking and join propagation: worker enforcement, WP02 authority at dispatch, durable nested assignments, verified receipt persistence/checkpoint integration, conflict storage, triggers, loop detection, emergency stop and WP06/WP07 handover stay open.
