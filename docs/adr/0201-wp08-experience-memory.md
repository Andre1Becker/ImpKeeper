# ADR 0201 — Experience records with provenance, verification and source invalidation

- Status: accepted 2026-12-30 for beta D1 (WP08); implementation `e7d1b04` with follow-up `e7c0615f`, CI run [52640939959](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52640939959) green on all four jobs and fixture evidence in [records-02](../packages/evidence/WP08/records-02.md#slice--experience-provenance-verification-and-source-invalidation-beta-d1); knowledge contract 6, orchestrator contract 52, schema 50 via migration `0050_knowledge_experience.sql`
- Decision scope: WP08 beta D1; knowledge contract 6, orchestrator contract 52, schema 50; no event type, no new crate, no UI.

## Context

Round 22 Q281 decides experience memory as a new WP08 record kind `experience` (verified solution, failed approach or root cause with evidence references), project-scoped by default and global only through the existing approval-bound promotion without project facts. Decay marks it `stale` when a referenced source revision changes or after a configurable age; contradictions use the existing flag. Unverified experiences are kept but never influence routing.

The schema-49 tree has five `MemoryKind` values with a CHECK constraint in migration `0023`, no experience-specific shape, no host call to verify or contradict an experience with evidence, no decay path, and retrieval that scores every stored record without checking verification, source revisions or age. There is no WP11 adaptive router yet; the WP08 retrieval/ranking boundary is the only routing-facing surface available in this slice.

## Decision

- **Durable shape.** Migration `0050_knowledge_experience.sql` rebuilds `knowledge_records` (same 18 columns, preserved rows) with the `memory_kind` CHECK extended by `experience` and three nullable columns: `experience_outcome` (`verified_solution`/`failed_approach`/`root_cause`), `experience_root_cause` (fixed Q103 cause) and `experience_max_age_seconds` (1..=31_536_000). Validation is fail-closed: non-experience records carry no experience columns; experience records require an outcome, require a Q103 cause only for `root_cause`, require 1..=16 bounded evidence references (path + revision) except global records, which carry no project sources.
- **Scope and promotion.** Saving an `experience` record directly at `global_memory` fails `knowledge_experience_project_scoped`; the existing approval-bound `resolve_global_promotion` is the only global path and clears the source list so no project source facts cross into global memory. Repetition still grants nothing.
- **Verification.** `resolve_experience_verification(project_id, knowledge_id, decision, evidence, actor, authorized_change, clock, redactor)` maps `verify`/`contradict` to `verified`/`contradicted`, replaces the evidence references, keeps title/content/identity immutable, bumps revision, redaction-checks fail-closed and stores the result in one immediate transaction. Contradiction is surfaced by the existing `unresolved_contradiction` flag and clears when verified. Global experience carries empty evidence and has no reachable verification or contradiction transition (empty evidence fails `knowledge_input`, non-empty evidence fails the global empty-sources rule); its promotion-time status is final and it is never persisted `stale`.
- **Decay and retrieval guard.** `apply_experience_decay(project_id, clock, redactor)` marks verified experience `stale` when any referenced source path is absent from the active index scope or its indexed revision differs from the recorded source revision, or when the injected clock reaches `updated_at + experience_max_age_seconds`. The call is project-scoped and refuses `global`; global experience is never persisted `stale`, and retrieval still excludes it at age. Retrieval independently skips experience whose status is not `verified`, whose source revisions are absent/changed in the active entries, or whose age passed, and reports explicit skipped counters; unverified/contradicted/stale records stay stored and listable.
- **Deletion.** `delete_knowledge_record` already removes the only stored row and search reads records fresh; a fixture proves an experience hit disappears after deletion with no derived row reproducing it.
- **Versions.** Knowledge contract 5 to 6 and orchestrator contract 51 to 52; schema 49 to 50 via migration `0050`; all other contract versions unchanged.

## Consequences

- Verified experience can influence retrieval (and future WP11 routing); unverified, contradicted, stale, source-invalid and age-expired experience cannot, and is visible through listings and skipped counters.
- The schema rebuild touches the knowledge schema guard and schema-49 literals across test targets; the migration is forward-only and preserves existing record columns.
- Global experience carries general guidance only; project evidence references stay project-scoped.
- WP11 scoring, live embedding/ranking evidence and UI remain open.
