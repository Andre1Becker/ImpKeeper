# ADR 0031 — Enforce worker token, cost and deadline limits through a host-owned meter

- Status: accepted for the WP05 local fixture slice (2026-12-17)

## Context

[ADR 0026](0026-wp05-fixture-delegation-admission.md) admitted bounded delegation before worker integration but explicitly left worker enforcement open: token, cost and deadline limits were validated only after the callback returned, against a self-reported `Claim::Succeeded { usage }`. A fixture worker could spend past its allowance or keep working after its deadline and only be rejected afterwards, and the host had no trusted per-assignment usage record. Round 5 Q61 requires token, cost and time budgets per assignment and Q65 requires treating subagent reports as claims.

## Decision

Hand every fixture worker a host-owned `Worker` handle bound to its child scope instead of raw self-reported usage:

- `Claim::Succeeded` carries evidence only; usage is recorded by the host when the worker calls `Worker::charge(Usage)`. `Worker::charge` first checks the injected monotonic deadline and then remaining tokens and cost against the same capacity that nested admissions debit; a successful charge debits remaining allowance and accumulates `spent`. `Worker::check_deadline` checks the same deadline; `Worker::remaining` returns a read-only `{tokens, micros_eur, seconds}` snapshot (floor seconds, zero at or after expiry), `Worker::spent` returns the meter's direct recorded usage (nested child charges are metered on the child scope and already debited from this allowance as reservations) and `Worker::violation` exposes the recorded failure.
- The first refused charge or expired deadline check records a sticky violation (`Rejection::Deadline` before `Rejection::Budget`, token and cost both checked before any debit). Every later `charge`, `check_deadline` and nested `run` call on that worker returns the first violation and no further allowance is debited; a recorded violation takes precedence over `NestingUnsupported` in durable mode. A refused charge debits nothing, including a deadline refusal on an over-budget charge.
- A worker that returns a success claim after any violation, or returns at or after the child deadline without any meter call, resolves as `RequiredFailed`/`OptionalFailed` according to its requirement; its receipts are never verified. Admitted reservations stay irrevocable and no charge or reservation is refunded on failure, panic unwind or expiry.
- Nested `Worker::run` uses the same admission, remaining-budget and deadline rules (including the parent child-deadline ceiling) and refuses after a violation with the sticky violation. `run_durable` passes the same meter whose `Worker::run` disables in-memory nesting (`Rejection::NestingUnsupported` when no violation is recorded). Nested durable slots use `DurableWorker::run` added by [ADR 0033](0033-wp05-nested-delegation-slots.md) (partially supersedes this nesting restriction). The durable root slot settles as failed (required or optional by assignment) when the host resolution is failed.
- Enforcement is cooperative at the host-owned meter and checkpoints (charge, explicit deadline check, post-callback deadline check). Meter calls are check-time snapshots on the injected monotonic clock with capacity updates linearized by the scope mutex; post-callback checks remain authoritative and a concurrent violation cannot overspend the allowance. It is not process preemption, callback cancellation or a provider meter; the fixture performs no real work and makes no external calls.

The orchestrator contract version becomes 5; SQLite schema remains 6 and no migration is added.

## Trade-off

Removing self-reported `usage` from `Claim::Succeeded` changes the fixture callback signature and every existing fixture call: workers now charge through the meter before returning evidence. The meter cannot stop a synchronous callback that ignores an error and keeps computing; it guarantees that such a run can never verify, and that no allowance can be overspent. Durable nested assignments, persisted receipts/checkpoints, host-side task blocking on a dispatch authority denial, competing-write storage, loop detection, triggers and emergency stop remain open.
