# Scope and budget

[WP05-orchestrator](../WP05-orchestrator.md)

## Objective and non-goals

Build the persistent orchestrator described by the [project brief](../../agent-harness-project-brief.md), [Round 5](../../round-5-decisions.md) and the [work plan](../../work-plan.md): a durable task queue and task state machine, checkpoints paired with the effect journal, leases with fencing, restart recovery that resumes only eligible work, task controls (pause, resume, stop, cancel, steer, retry and restart), bounded delegation with separate context budgets, triggers and scheduling, evidence-gated completion, bounded loop detection and a persistent emergency stop.

The package acceptance scenario is: kill the process mid-task, restart and resume without duplicate effects; test pause, cancel and steer. Every slice is exercised with deterministic fixtures, injected clocks and local SQLite databases only.

This brief does not authorize live model calls, real accounts or credentials, production or physical device access, remote deployment, spending, or activation of schedules, triggers or monitoring. Real provider selection and quota/failover remain WP06, context compression/rotation remains WP07, retrieval remains WP08, extensions WP09, telemetry WP10, adaptive routing WP11, interface WP12/WP13, optimization WP14 and release WP15. WP04's in-memory fixtures are not durable recovery evidence; WP05 must exercise the cross-package checks at its own boundary before gate C.

## Scope

- Proposed implementation paths: a `crates/impkeeper-orchestrator/` crate holding the task state machine, queue/lease flow, recovery pass and controls; minimal contract additions in `impkeeper-core` (lifecycle states, wait reasons, resume policies); durable schema and queries in `impkeeper-storage` (new migration `0004_orchestrator.sql` and later migrations only when separately scoped); fixture wiring in `impkeeper-cli` and synthetic data under `fixtures/`. Do not weaken existing policies, migrations or completed package result records.
- Record agreed interfaces in `docs/contracts/orchestrator-contracts.md` before parallel implementation and record significant trade-offs under `docs/adr/`. Extend `scripts/` and `.github/workflows/ci.yml` only for reproducible WP05 gates; keep default CI live-call-free.
- Permitted tools after approval: local Rust/Git toolchain and existing CI gates; fake clocks; disposable SQLite databases and project roots; isolated subprocesses and loopback fixtures; public versioned specifications; pinned build dependencies subject to the existing license and dependency policy. No real credentials or devices, external transfers, live provider calls or elevated execution.

Agree these contracts before parallel implementation:

1. **Task lifecycle and queue:** persisted lifecycle states, explicit wait reasons with resume policies and optional next-eligible times, transition validation with optimistic versioning, durable FIFO queue order and leases with owner/epoch fencing and heartbeat expiry. A conversation is not an execution lease.
2. **Checkpoints and recovery:** versioned, redacted checkpoints (goal, progress, remaining work, decisions, dependencies, artifact references and integrity, verification, usage, pending approval references, external-effect references and next step) that never store authority or hidden reasoning; recovery validates schema, reclaims only expired leases, reconciles journaled effects before replay and resumes only eligible work, reporting resumed and blocked tasks with fixed reasons.
3. **Controls and steering:** explicit pause, resume, stop, cancel, steer, retry and restart semantics; steering is versioned and invalidates only affected steps and approvals; retry creates a new attempt using retained evidence and restart creates a fresh attempt under explicit settings; no control erases prior effects or evidence.
4. **Delegation, triggers and emergency stop:** bounded specialist assignments with separate token/cost/time budgets, depth/concurrency limits (four children per parent, depth two, two concurrent expensive reasoning agents) and structured evidence-only results; explicit triggers with time zones, daylight saving, missed runs, deduplication and no implicit activation; persistent emergency stop independent of task state with selective owner release.
5. **WP06/WP07 handover:** agree task identity, evidence, pending approvals and effects, attempt history and authority revalidation across session rotation, provider change and failover before those packages integrate; references to old grants or checkpoints never restore authority.

## Budget

Proposed cap: up to 12 agent-hours for the first durable-lifecycle/recovery slice and 28 agent-hours total, including implementation, fixtures and review. €0 external spend; no live calls, accounts or schedule activation. Stop for owner review before exceeding either cap or widening access. Record wall time and any available token usage separately from this estimxternal spend (€0); token usage unavailable.
