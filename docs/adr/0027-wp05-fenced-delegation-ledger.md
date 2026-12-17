# ADR 0027 — Fence durable delegation slots to the parent task attempt

- Status: accepted for the WP05 local fixture slice (2026-12-17)

## Decision

For root-level fixture callbacks, reserve a caller-supplied logical slot on the parent task after process-local admission and before running the callback. SQLite serializes reservation and settlement in separate immediate transactions. Both require the current task version, open attempt and unexpired owner/epoch lease. Construct the fence from a single matching task, attempt and lease claim. Recheck the fence after reservation before invoking the callback, without retaining a SQLite transaction across the callback. A task may never reserve the same slot twice, even on a later lease or attempt. An interruption leaves `started` visible for reconciliation; neither recovery nor a replacement lease settles or replays it. Only a trusted host can pass a verified outcome to storage. The ledger records a fixed outcome, not worker text, receipt contents or permissions.

## Trade-off

A process may exit after reservation but before any work runs, or while verification is in progress. Both cases are intentionally indistinguishable as `started`; a durable reservation is not proof of dispatch. The fixture runs outside the SQLite lock. This does not authorize or fence a real worker after dispatch, persist token/cost accounting or nested children, publish events or checkpoints, or enforce required/optional joins. Those remain integration work.
