# ADR 0030 — Revalidate live WP02 authority before durable delegation dispatch

- Status: accepted for the WP05 local fixture slice (2026-12-17)

## Context

[ADR 0027](0027-wp05-fenced-delegation-ledger.md) fences a durable delegation slot to the parent task attempt and lease, and recovery already evaluates live WP02 grant, approval and credential state ([ADR 0025](0025-wp05-steering-and-authority-revalidation.md)). The durable root delegation path still dispatched its fixture worker without consulting those stores, so a revoked grant, pending or invalidated approval, wrong-scope approval or locked vault could not stop a child spawn. The threat model requires spawn and action dispatch to revalidate policy, and the [WP04/WP05 handover contract](../contracts/handover-contracts.md) requires required failures to propagate without inheriting parent authority.

## Decision

Extract the recovery authority evaluator into one shared read-only function and require an explicit authority context on every durable root delegation dispatch:

- `Assignment` carries a trusted host-supplied `risk: RiskTier`.
- `DurableAssignment` carries `authority: &DelegationAuthority<'_>` with `stores: Option<AuthorityStores<'_>>` and explicit `refs: TaskAuthorityRefs`. The stored reference set is owned by the context; absence of stores with non-empty references fails closed with `authority_missing`. An explicit reference set with no ids requires no WP02 authority, matching the recovery contract for an explicit clear refs entry.
- The shared evaluator checks grants in listed order (`grant_missing`, `grant_denied` for wrong project or task, `grant_revoked`, `grant_consumed`, `grant_expired`), then approvals listed plus those referenced by checked grants (`approval_invalidated` from stored steering records, `approval_missing`, wrong project/task scope `approval_denied`, `approval_expired`, `approval_pending`, `approval_denied`, `approval_invalidated`, `approval_consumed`), then the read-only credential probe (`credential_locked`, `credential_unavailable`). It never consumes a one-time approval or grant and never unlocks or decrypts the vault.
- Listed approvals must additionally equal the canonical `delegation_approval_scope(fence, slot, assignment, credential_id)`: project, task, tool `delegation`, operation `dispatch`, target slot, parameters derived from the full assignment and budget, credential scope from the referenced credential id, and the declared risk. A matching hash is not accepted without the exact field binding; a mismatch fails `approval_denied`. This exact-scope check runs after the shared evaluator's fixed-order checks, so a lifecycle failure (for example a locked credential) takes precedence over a scope mismatch; the request is still denied either way. Grant-referenced approvals are lifecycle-checked only, because they bind the downstream credentialed call rather than the delegation itself.
- The check runs after assignment validation and root-depth validation and before admission, budget debit, `start_delegation`, slot reservation, callback entry or settlement. A denial leaves no slot row, no dispatch counter increment, no task/version/event/checkpoint/lease change and no parent budget debit; the host receives `DurableError::Authority(label)` and must decide whether to block or wait the task.
- The check is a read snapshot before dispatch, like the pre-callback fence check, not a lock over worker execution. One-time approval and grant consumption stays with the credentialed call boundary.

The orchestrator contract version becomes 4; SQLite schema remains 6 and no migration is added.

## Trade-off

Changing `DurableAssignment` to require the authority context removes the unvalidated dispatch call shape; existing fixtures pass an explicit empty reference set when no authority is referenced. The exact approval binding makes approvals slot- and assignment-specific, so reusing a generic task-scoped approval for a new slot or changed objective now fails instead of silently authorizing a different child action. The check remains fixture-only: worker-enforced budget/deadline, durable nested assignments, verified receipt persistence/checkpoint integration, conflict storage, loop detection, triggers, emergency stop and WP06/WP07 handover stay open.
