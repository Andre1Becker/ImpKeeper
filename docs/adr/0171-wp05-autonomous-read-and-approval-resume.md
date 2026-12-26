# ADR 0171: Autonomous routine read and resume on a granted approval

**Status: accepted** (2026-12-26, standing owner approval; independently reviewed, implementation CI passed).

## Context

[Round 25](../round-25-decisions.md) Q308 makes Autonomous the default: routine operations on declared targets run without per-action prompts and only R4 asks; Q310 keeps the runtime invariants. `impkeeper run` and `serve` still asked before the read-only report read (`R0Observe`) unless `--approve-read` was set, and an approved task stayed `waiting` with resume policy `manual` until the owner also pressed Resume. The owner reported both on 2026-12-26.

## Decision

- `run` and `serve` approve the routine report read by default. `--ask-read` restores asking. `--approve-read` stays accepted so existing scripts keep working, and conflicts with `--ask-read`. No other approval is granted automatically.
- The service loop requeues a task that waits for an approval once the latest record of the exact read scope is a usable grant: `approved`, not expired and newer than the last emergency stop. The check is read-only; the runner still revalidates and consumes the approval.
- The requeue uses the existing guarded `requeue_waiting` transition, which refuses an active or unreleased emergency stop, a stagnation block and a changed task. Pause, stop and cancel move the task out of `waiting`, so they are never overridden. An emergency halt is never cleared.
- The stored wait keeps resume policy `manual`, so restart recovery and due-time wake-ups behave as before; quota, credential, input and budget waits are unchanged.
- The runner contract version goes to 34 and the interface contract version to 45. No migration, product API or schema change.

## Alternatives

- **Requeue inside the approval decision route.** Couples the security boundary to task control and misses decisions made while the service is down or by another process.
- **Store the wait with resume policy `auto`.** The generic due-time wake-up would block the task without an authority context instead of waiting for the decision.

## Consequences

- A report read now happens without a prompt. It is bounded to the declared report inside the declared project root, in the isolated read-only worker, with the same journal and task events and the emergency stop unchanged.
- A task that already waits with a pending request when the service is upgraded stays waiting until the owner approves it (it then resumes by itself) or resumes it.
- Approval waits of other producers (extension workflows, impact budget) are not requeued by the service loop.
