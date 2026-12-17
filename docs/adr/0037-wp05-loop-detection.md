# ADR 0037 — Detect repeated step outcomes durably and enforce bounded loop stops

- Status: accepted; owner approved scope on 2026-12-17, local fixture implementation recorded pending review
- Decision scope: WP05, orchestrator contract 10, SQLite schema 10; checkpoint payload schema remains 1

## Context

Round 5 Q72 requires detecting repeated calls, errors, rewrites, oscillation, unchanged reads, excess compression, unproductive spending, repeated delegation and narration without action, changing strategy after two identical failures by default, reassessing or seeking review, then pausing with evidence, while distinguishing slow healthy jobs. The [WP05 brief](../packages/WP05-orchestrator.md) acceptance row requires two identical failures to enforce a bounded stop with evidence instead of idle repetition and a healthy long job not to be stopped as a loop. Until now the orchestrator persisted no step-outcome history, so repetition was only visible in process-local state and recovery could not report it.

## Decision

- One forward-only migration, `0010_loop_detection.sql`, raises `DB_SCHEMA_VERSION` to 10. `step_outcomes` retains bounded host-recorded outcomes per project/task/attempt with a monotonically increasing task-scoped `seq`, a fixed kind (`failure`, `tool_call`, `rewrite`, `read`, `delegation`, `narration`, `compression`, `spend`), an opaque host-computed fingerprint token and step number. `loop_stops` retains bounded stop records per task (`ordinal`, attempt, trigger, time), `loop_evidence` retains at most 8 evidence entries per stop (position, attempt, kind, fingerprint, occurrences, first/last sequence and step) and `loop_strategy_changes` retains versioned per-attempt strategy tokens with redacted notes. Rows are never deleted and no rows are backfilled.
- Recording one outcome is a single immediate transaction under the claim-bound `DelegationFence` (current task version, open attempt, unexpired owner/epoch lease; existing fence labels apply). Inputs must be bounded tokens (`[A-Za-z0-9_.:-]`, max 128 for fingerprints and strategy tokens, step `>= 0`); worker or model text never supplies persisted fields, and a redactor that changes the fingerprint fails closed with `loop_redaction` before any write. At most 64 outcomes are retained per attempt (`MAX_STEP_OUTCOMES_PER_ATTEMPT`); exceeding the bound fails with `loop_record_limit` without a partial write. A non-stopping outcome does not change task status, lease, version or events.
- Detection is deterministic over retained outcomes of the current attempt and examines the newly recorded outcome in fixed priority order:
  1. `repeated_failure` when the new `failure` outcome makes two identical failure fingerprints in the attempt (Q72 default). The threshold is fixed and cannot be disabled or raised.
  2. `oscillation` when the last four outcomes alternate two distinct `(kind, fingerprint)` pairs (`A, B, A, B`).
  3. `repeated_outcome` when a non-failure kind reaches its fixed repetition threshold.
  Thresholds per kind: `failure` 2; `tool_call`, `rewrite`, `read`, `delegation`, `narration` and `spend` 3; `compression` 4. Evidence records each triggering group's kind, fingerprint, occurrence count, first/last sequence and first/last step (one entry for repeated outcomes, two for oscillation), bound to `MAX_LOOP_EVIDENCE = 8`.
- A detection commits the bounded evidence, the fixed wait reason `loop_detected` and one `task_status_changed` event (carrying trigger, ordinal and evidence count) in the same transaction, transitions the task to `blocked`, releases the lease and increments the task version. Detection never claims, retries, invokes a model or dispatches work by itself. Reopening or recovery keeps the task blocked; recovery reports the persisted `loop_detected` reason instead of the generic `blocked` label. Claims already exclude blocked tasks.
- Explicit trusted-host recovery requires `record_strategy_change` for a loop-blocked task: it validates the current task version, current attempt, bounded strategy token and bounded note, redacts the note before persistence and in the event, stores a versioned strategy-change row for the attempt, increments the task version and appends `task_strategy_changed` in one transaction while leaving the task blocked. A plain `resume` of a loop-blocked task without a recorded strategy change fails with `loop_strategy_required` and changes nothing; with a strategy change the attempt resumes normally. The first stop re-arms detection for the next attempt, and an explicit `retry` after the first stop is allowed. A second loop stop for the same task refuses `resume` and `retry` with `loop_escalation_required` (escalation takes precedence over a strategy change) and leaves only an explicit fresh `restart` with changed settings or owner review; stop records and evidence persist across attempts.
- Detection depends only on recorded outcome fingerprints and never on elapsed time, heartbeat count or step count alone, so a slow healthy job that heartbeats and records distinct or no outcomes is never blocked. All schema-10 storage APIs (`record_step_outcome`, `list_step_outcomes`, `list_loop_stops`, `record_strategy_change`) fail closed with `InvalidInput("loop_detection_schema")` before migration 0010; resume/retry loop guards skip cleanly when the tables are absent so schema-9 upgrades keep their previous behavior.

## Consequences

- The orchestrator owns a durable, bounded repetition ledger and an evidence-backed stop boundary; the host remains responsible for supplying trustworthy outcome fingerprints and must hash or canonicalise worker/model output outside this boundary. Slow healthy jobs keep running and stay claimable after lease expiry.
- A stop is idempotent per transition (one blocked transition per detection), retains evidence across reopening and recovery, and cannot be cleared by a generic resume. Escalation is bounded at two stops per task; recovery still requires human/owner review before any further attempt.
- No new dependencies, providers, accounts, credentials, schedules, network effects or model calls are introduced. Schema-9 databases must migrate forward.

## Alternatives rejected

- Time-based or step-count-based heuristics: would falsely stop slow healthy jobs and contradict Q72.
- Persisting raw prompts, tool output or transcripts to compare repetition: leaks canaries and violates worker-claim non-authority; host-computed opaque tokens are sufficient.
- Automatically retrying or clearing the block after a timer: a timer never grants authority; Q72 requires reassessment/escalation with evidence.
- Raising or disabling the identical-failure threshold from the worker or model side: worker claims are not authority; the default stays fixed.

## Follow-ups

Triggers/scheduling with daylight-saving and missed-run handling, persistent emergency stop with selective owner release, WP06/WP07 handover, excess compression/rotation (WP07), unproductive-spending and provider quota limits (WP06/WP10), live worker enforcement and real toolchain execution beyond fixtures remain later work. This slice does not close WP05 or Gate C.
