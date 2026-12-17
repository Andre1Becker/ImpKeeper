# ADR 0028 — Reconcile interrupted delegation slots only from trusted host outcome

- Status: accepted for the WP05 local fixture slice (2026-12-17)

## Context

[ADR 0027](0027-wp05-fenced-delegation-ledger.md) leaves a slot `started` when a fixture process crashes, a lease expires or is reclaimed, steering changes the task version, or an attempt closes. A `started` row is still not proof of dispatch, and the original fence can no longer settle it. Treating the row as a replay permission or letting recovery invent an outcome would hide an uncertain child result.

## Decision

Expose read-only listing of durable slots per task and per project. Derive `interrupted` from the recorded fence against the current task version, status, attempt, open attempt row, lease project/owner/epoch and unexpired lease at the injected clock; never persist an interruption flag or add a state. Keep listings project-scoped and deterministically ordered.

Allow a trusted host to reconcile a `started` slot only to a fixed settled outcome (`verified`, `required_failed` or `optional_failed`) after verifying it itself. Reconciliation requires the original fence to be non-current, preserves the existing required/optional outcome compatibility, updates only the slot state and `finished_at` in one immediate transaction, and never invokes a callback or replays work. A slot whose fence is still current must settle through the original worker fence. Reconciliation changes no task status, version, event, checkpoint, lease or authority, and stores no worker text or receipts.

Recovery, leases and claims do not automatically settle or replay a `started` slot. Callers list interrupted slots and choose an explicit host reconciliation outcome.

## Trade-off

No schema migration is required and the previously accepted claim/retry behavior stays intact. Listing depends on the caller-supplied clock, and an interrupted slot remains ambiguous until the trusted host supplies an outcome. Task-level blocking on interrupted required slots, required/optional join propagation, worker enforcement, WP02 authority at dispatch, and verified receipt persistence remain integration work and are not claimed by this fixture slice.
