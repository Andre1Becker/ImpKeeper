# ADR 0180 — Arbitrate conflicting non-write agent results by explicit selection

- Status: accepted (standing owner approval)
- Decision scope: WP05, orchestrator contract 44, SQLite schema 39

## Context

Round 22 Q277 requires conflicting non-write results to go through explicit candidate selection: evidence comparison, optionally independent review, otherwise the owner, never majority voting alone. [ADR 0036](0036-wp05-competing-write-conflicts.md) covers writers only; its candidates are write targets with a base revision and are promoted through the effect journal. A non-write result has no base revision and no effect to apply.

## Decision

- Separate tables `result_candidates` and `result_conflicts` (migration `0039_result_conflicts.sql`). Candidates are keyed by project, task and candidate ID and grouped by attempt and a host-declared subject. Only a result digest, a relative artifact reference and a verified delegation receipt ID of the current attempt are stored, never result content.
- Conflict detection is exact: two different digests in one group open a conflict. No model compares meanings. A differing result that exceeds the 16-candidate limit still opens the conflict, which only the owner can then decide. Attempts are not compared with each other: a new attempt supersedes earlier results, and an open conflict prevents a new claim.
- An open result conflict joins the ADR 0036 guard: no claim, no successful completion, no impact admission, no fork, and recovery blocks with `conflict_review_required`.
- Selection is explicit and binds the current task version and candidate count. Three paths exist:
  1. Evidence: host-declared classes `claim` < `source` < `check`. One digest must hold a strictly higher class than every other digest, with a delegation slot no rival uses (receipt numbers repeat across slots, so slots are compared). The number of candidates is never counted.
  2. Independent review: a reviewer that produced none of the task's candidates, with a verified receipt from a slot that backs none of them, selects a candidate of the highest present class.
  3. Owner: an exact-scope WP02 approval bound to the candidate, its result digest and the candidate count selects any candidate; the approver is recorded as the decider.
- Resolved conflicts are final. There is no discard: a task whose results are all wrong stays blocked until the owner decides or cancels it.

## Consequences

- Producer, reviewer and evidence-actor IDs, subjects, evidence classes, the match between a result digest and its receipt's slot, and the real independence of distinct slots are trusted-host facts; the library cannot prove them.
- The storage method performs no approval check; only the orchestrator owner path does.
- A conflict opened mid-run does not stop runner dispatches that bypass impact admission.
- Undeclared or differently named subjects are not compared.
- Review evidence is created by a delegation and therefore needs a live lease; without one the owner decides.
- There is no runner integration, event type, product API or UI.

## Alternatives rejected

- Reusing `write_candidates` with a reserved target prefix: collides with real paths and would require a fake base revision and applier.
- Majority or weighted voting: excluded by Q277.
- Automatic selection on registration: the decision would depend on arrival order.
