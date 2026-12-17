# ADR 0036 — Persist competing-write conflict records and require explicit candidate promotion

- Status: accepted for local fixture implementation (scope approved by the owner)
- Decision scope: WP05, orchestrator contract 9, SQLite schema 9; checkpoint payload schema remains 1

## Context

The [WP04/WP05 handover contract](../contracts/handover-contracts.md#isolated-competing-writes) already keeps two conflicting writers in separate isolated roots and reports both retained candidates with `conflict_review_required`, but only in memory. Round 5 Q64 requires tracking ownership, intended scope, base revision, changes, artifacts, dependencies, conflicts, verification and merge readiness; the handover contract assigns durable conflict storage, promotion of a chosen candidate, reconciliation and owner review to WP05. A shared-base promotion is an external effect and must not be repeated blindly after an uncertain crash boundary.

## Decision

- One forward-only migration, `0009_competing_writes.sql`, raises `DB_SCHEMA_VERSION` to 9. `write_candidates` retains one row per registered candidate with bounded writer ownership, intended scope, canonical relative target, base-revision token, relative artifact reference, integrity token, host-resolved evidence ID, and verified/merge-ready constraints. `write_conflicts` retains at most one group per project/task/attempt/target/base with state `open`, `resolved` or `discarded` and resolution provenance. No backfill; a schema-8 database never invents conflict records. Candidate rows and decisions are never deleted.
- Candidate registration is one immediate fenced transaction. It validates tokens and relative paths (no absolute path, empty/`.`/`..` segment or control characters), rejects unverified or not-merge-ready input, duplicate candidate tokens in the task, base revision disagreement for the same attempt and target, more than 16 candidates in one group, a closed group, and evidence IDs that are not backed by a retained verified delegation receipt in the same project and task. The fence is the existing claim-bound `DelegationFence`; worker or model text never supplies persisted fields. A single verified writer remains conflict-free; a second verified candidate for the same attempt, canonical target and base opens an `open` conflict group retaining all candidates.
- An open conflict blocks `Completed` completion with `ConflictReviewBlocked` (orchestrator label `conflict_review_required`), excludes the task from `claim_next_task`, and is persisted as `blocked` with reason `conflict_review_required` by recovery. Recovery blocks the task before counting it as a normal candidate unless the only dispatched journal row is an in-flight promotion, in which case it reconciles that promotion first. Blocking changes no candidate or conflict row. Pre-schema-9 claim and finish paths skip the guard when the conflict tables are absent so schema-8 upgrades keep their previous behavior.
- Promotion is an explicit trusted-host operation, never a worker or model callback. It requires a live WP02 authority context with at least one exact-scope approval (`conflict_promotion_approval_scope`: project, task, tool `conflict`, operation `promote`, target, attempt, base and candidate parameters, risk `R2Modify`, no credential scope). The authority check runs read-only before any mutation; missing stores fail `authority_missing`, empty approval IDs fail `approval_missing`, lifecycle failures use the shared labels, and scope mismatch fails `approval_denied`. The operation then requires the current task version, a non-terminal task that is neither `draft` nor `reconciling`, an open matching group, and candidate membership in that group/target/base.
- Promotion intent is written to the WP01 effect journal under deterministic idempotency and effect keys (`conflict_promotion_idem_key`, `conflict_promotion_effect_id`) with a `conflict_promotion` payload carrying host-held candidate metadata; non-identity metadata is redacted before persistence and any redaction that changes identity fields fails closed with `conflict_redaction` before journal creation. A prepared intent moves to dispatched under the same key and invokes the host-supplied applier once. Confirming or reconciling the effect resolves the conflict row to `resolved` in the same transaction; a late failure rolls back both the journal transition and the conflict update. A dispatched intent resumed by an explicit call or recovery uses authoritative read-back first: `Applied` confirms, `NotApplied` dispatches once under the same key, and `Unavailable`/`Ambiguous` marks the effect uncertain and the task `reconciling` with `reconciliation_required` and zero automatic retry. Promotion never reruns workers or verification.
- Discard is a separate explicit request with expected task version, actor, target and base. It rejects a missing or closed group and any prepared/dispatched/uncertain promotion for that group with `conflict_promotion_pending`, sets `discarded` with resolution provenance and keeps every candidate. Promotion and discard return the updated conflict; read APIs list candidates and conflicts deterministically (conflicts by attempt/target/base; candidates by attempt/target/base/created time/candidate) under the project/task scope. All schema-9 storage APIs fail closed with `InvalidInput("competing_writes_schema")` before migration 0009.

## Consequences

- WP05 owns a durable conflict record and explicit review boundary; the WP04 handoff fixture remains in-memory evidence and is not replaced by this slice. Live worker enforcement, automatic merge strategies and conflict resolution UI remain outside this slice.
- Promotion is journaled, idempotent and reconciled rather than last-writer-wins. Losing candidates remain reviewable; blocking a task never changes conflict data.
- Schema-9 APIs are unavailable on older databases; callers must migrate forward. The design adds no new dependencies, providers, accounts, credentials or schedules.

## Alternatives rejected

- Auto-merging or automatically choosing a winner: violates Round 5 Q64 and the owner-review boundary.
- Deleting losing candidates: destroys review evidence.
- Applying a selected candidate directly without the effect journal: a crash after applying but before local confirmation could not distinguish applied from unapplied without a duplicate promotion risk.
- Persisting worker-supplied candidate text, paths or receipts: worker claims are not authority and could leak canaries or host paths.

## Follow-ups

Loop detection with bounded stops, triggers and scheduling, persistent emergency stop with selective owner release, WP06/WP07 handover and live worker enforcement remain later WP05 work. This slice does not close WP05 or Gate C.
