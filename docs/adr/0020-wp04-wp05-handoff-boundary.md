# ADR 0020 — Agree a versioned WP04/WP05 handoff contract and exercise workflow semantics in the runtime fixture

- Status: accepted (WP04 handoff slice, 2026-12-17)
- Context: the [WP04 brief](../packages/WP04-runtime-tools.md) requires agreeing typed dependency and evidence results, delegation limits and the isolated-write/conflict boundary with WP05 before integrating, and the [work plan](../work-plan.md) lists the shared WP04/WP05 gate (cycle rejection, required/optional failure semantics, parallel joins, delegation depth/concurrency/budget, isolated competing writes retained for conflict review). WP04 must not implement an independent scheduler or claim durable recovery.

## Decision

- Record the handover boundary in the versioned [handoff contract](../contracts/handover-contracts.md) (`HANDOVER_CONTRACT_VERSION = 1`). The runtime receives a trusted typed workflow DAG with explicit dependencies, optional flags, delegation depth, budget cost and write targets, validates structural limits before dispatch and runs ready nodes as supervised sandboxed workers with bounded concurrency.
- Enforce deterministic failure semantics: required failures fail the workflow, stop new dispatch and skip dependents; optional failures are isolated and still satisfy their dependency edges; completion requires a bounded worker payload with `ok: true` and the expected action; outcomes follow fixed precedence (`failed` > `cancelled` > `budget_exhausted` > `conflict_review_required` > `completed`).
- Detect competing writers by declared canonical `write_target`, bind each writer to its own isolated root in the fixture, retain both candidates untouched and signal `conflict_review_required` instead of merging. Persistence, reconciliation, promotion and scheduler/recovery behavior remain WP05 scope and are carried forward.
- Expose the runtime fixture as `synapbench handoff-fixture --scenario <name>` reusing `synapbench-dryrun-worker`; keep the default CI live-call-free.

## Consequences

- The shared WP04/WP05 acceptance semantics have local fixture evidence before WP05 integration begins, and the contract is the agreed interface for that integration.
- This does not close the cross-package gate: durable task/journal state, leases, restart recovery, stale leases, waiting reasons and a shared global worker pool must be exercised at the WP05 boundary.
