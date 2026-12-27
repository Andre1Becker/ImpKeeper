# ADR 0179 — Fork a task from a recorded checkpoint and guard effects across the fork family

- Status: accepted (standing owner approval)
- Decision scope: WP05, orchestrator contract 43, runner contract 38, SQLite schema 38

## Context

Round 22 Q275 defines checkpoint branching as a fork into a new task with its own worktree, a link to the origin and re-checked authority. Journalled external effects are never re-executed and uncertain effects block the fork. Effect idempotency keys are task-bound, so a new task ID alone would dispatch the same effect again.

## Decision

- Migration `0038_task_forks.sql` adds `task_forks` (new task, origin, family root, checkpoint version, worktree reference). The worktree reference is a host-supplied relative reference, unique per project; no Git worktree is allocated, matching the ADR 0036 host-supplied isolated roots.
- A fork is one immediate transaction: emergency-stop gates, checkpoint lookup, refusal of any `dispatched` or `uncertain` origin or family effect (`fork_effect_uncertain`), queued task, checkpoint copy without pending approvals, and the link. Repeating the same request returns the existing fork; any other reuse of the task ID fails.
- Authority is never copied. The orchestrator checks trusted task facts and, when supplied, authority references against the new task ID.
- Effects are guarded live across the fork family, not by a snapshot: `prepare_effect` and `try_mark_dispatched` refuse a payload that another family member already dispatched (`fork_effect_already_executed`). A conflict promotion is identified by write target and base revision, because its payload carries task-local fields; `begin_conflict_promotion` applies the same guard before preparing the row. The origin is therefore also guarded against effects a fork performed. A runner in a fork continues from the family's confirmed receipt without dispatching.

## Consequences

- Effect identity is the exact stored payload. Two intentionally repeated effects with identical payloads inside one family are refused; a new task outside the family is required.
- The fork has its own empty impact ledger, approvals and leases.
- There is no generic undo, replay view, product API or UI.

## Alternatives rejected

- Copying journal rows under rewritten keys: depends on runner key formats and misses effects performed after the fork.
- A snapshot of inherited effects: misses later effects of the origin or of sibling forks.
