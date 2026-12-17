# Handoff contract — WP04 runtime to WP05 orchestration

**Status:** version 1 contract (`HANDOVER_CONTRACT_VERSION = 1`) for the shared WP04/WP05 handoff slice, created 2026-12-17. It extends the [runtime contract](runtime-contracts.md) and consumes the [WP02 policy and sandbox boundaries](security-contracts.md). The runtime fixture described here is in-memory evidence only: it does not implement persistence, a scheduler, leases, retries, crash recovery or the WP05 delegation lifecycle. Those remain WP05 scope and must be exercised at the WP05 boundary (carried forward, gate C).

## Typed workflow plan

- A trusted caller supplies a bounded `WorkflowNode` list. Each node carries `id` (1–64 ASCII alphanumeric/`_`/`-`), `tool`, `operation`, `target_project`, `risk`, `expected_action`, declared `dependencies`, `optional`, delegation `depth`, `budget_units` (≥ 1), optional `write_target` (canonical target string of a mutating node) and a supervised `ProcessSpec` job. Model or tool text never supplies authority, paths, limits or dependency structure.
- `dependencies` reference node ids; duplicate ids, empty workflows, unknown dependencies, self-dependencies and dependency cycles are rejected before any dispatch. `tool`/`operation`/`expected_action` are 1–64 characters from `[A-Za-z0-9_.:-]`, `target_project` matches the id charset, and `write_target` is a bounded relative path without empty/`.`/`..` segments; a dependency list may not exceed `limits.max_nodes`. Validation also enforces `node.depth <= limits.max_depth`, `limits.max_concurrency` in `1..=4`, `limits.max_nodes` in `1..=16`, `limits.max_depth <= 8`, `limits.budget_units >= 1` and `node.depth >= dependency.depth` (delegation depth never decreases). Cycle detection runs before depth-decrease checks so every cyclic plan is labelled `cycle`.
- Validation errors are fixed labels: `empty_workflow`, `too_many_nodes`, `invalid_limits`, `invalid_node_id`, `invalid_node_field`, `duplicate_node`, `unknown_dependency`, `cycle`, `depth_exceeded`, `depth_decreased`, `concurrency_out_of_range`, `invalid_budget`. A rejected plan spawns zero workers and produces no node reports.

## Dispatch, evidence and failure semantics

- For each node ready for dispatch the runtime checks cancellation, a global injected-clock deadline (a deadline without a trusted clock fails closed; an expired or clockless deadline fails the node with `failure_reason: deadline_expired` before any worker spawn), the remaining workflow budget, and the WP02 `PolicyEngine` with the configured profile, project, target project and isolation flags. `untrusted_context` is never populated.
- Budget: each dispatched node consumes its `budget_units` from `limits.budget_units`. A ready node whose cost exceeds the remaining budget is not dispatched and is reported `skipped_budget`; smaller ready nodes may still fit. Workflow outcome `budget_exhausted` applies when any node was skipped for budget and no failure or cancellation took precedence. With a shared pool, admission rejections and queued cancellations refund the node's units, re-queue nodes provisionally marked `skipped_budget`, and reset dependents marked `skipped_dependency_failed` for re-evaluation (see the [pool contract](pool-contracts.md)).
- Policy `Deny` or `Ask` records a `denial_reason` (fixed policy label, or `approval_required`; approval bindings are not part of this slice) and never spawns a worker.
- Allowed nodes run as sandboxed `ProcessSpec` workers through the shared `run_process_worker` supervisor (cleared environment, 32-byte `started` handshake, 4096-byte payload cap, injected-clock deadline, cancellation, kill/reap). The payload must be a bounded JSON object with `ok: true` and `action == expected_action`; only then is the node `completed` with that payload as evidence. Anything else is a failure with `failure_reason` (`missing_evidence`, `worker_unavailable`, `tool_timeout`); a success claim without matching evidence never completes. A panic in the dispatch thread (for example a fixture hook or custom clock) is caught and reported as `worker_unavailable`, so the scheduler cannot deadlock waiting for a result.
- Required node failure (denial, timeout, missing evidence, worker failure) fails the workflow (`failed`, `failure_reason` from the first failing node in input order), stops new dispatches, and marks undispatched dependents `skipped_dependency_failed` and other undispatched nodes `skipped_after_failure`. Already running parallel nodes finish and are recorded; results are never discarded silently.
- A node declared `optional: true` that fails is recorded `failed_optional` with the same reason fields, does not fail the workflow, and still satisfies its dependency edges: dependent joins proceed when all other dependencies completed. An optional node never upgrades a required dependency failure.
- Cancellation before dispatch marks ready pending nodes `skipped_cancelled` without spawning a worker; dependents of a failed or cancelled node are reported `skipped_dependency_failed` because dependency-failure propagation is evaluated before cancellation. In-flight workers return `cancelled`; the workflow outcome is `cancelled`. Outcomes take fixed precedence: `failed` > `cancelled` > `budget_exhausted` > `conflict_review_required` > `completed`.
- Events are derived deterministically from the final reports in input order: `workflow_validated`, per node `node_dispatched` (when a worker started), `node_completed`, `node_denied`, `node_failed`, `node_failed_optional`, `node_cancelled` or `node_skipped`, then one `conflict_review_required` marker when conflicts exist with a higher-precedence outcome (otherwise the terminal label carries it), then the terminal outcome label (`completed`, `failed`, `budget_exhausted`, `cancelled`, `conflict_review_required`).

## Bounded concurrency and parallel joins

- Ready nodes are dispatched in input order up to `limits.max_concurrency`; the scheduler fills free slots before waiting for results, so a deterministic `peak_in_flight` counts workers simultaneously in flight during a dispatch round. A join node is ready only after all its dependencies have terminal reports that are `completed` or `failed_optional`.
- The fixture proves a two-branch join with `max_concurrency = 2` (`peak_in_flight = 2`) and a bound with `max_concurrency = 1` (`peak_in_flight = 1`).

## Isolated competing writes

- Two nodes that declare the same `write_target` are a conflict group. Each writer is bound by the trusted caller to its own isolated project root (`ProcessSpec.current_dir` and sandboxed project root); the runtime never points two conflicting writers at the shared base and never merges the results. The shared base copy is never passed to a worker and is asserted unchanged after execution.
- When two or more conflicting writers complete, they are reported as retained candidates (`conflicts: [{write_target, candidates}]`) and the workflow outcome is `conflict_review_required` unless a higher-precedence failure or cancellation applies. The fixture asserts both distinct candidate files exist in their isolated roots when the scenario reports; those temp roots are removed when the fixture returns.
- Durable conflict storage, promotion of a chosen candidate, reconciliation and owner review belong to WP05; this slice only preserves both candidates and signals the review boundary.

## Fixture scenarios

`synapbench handoff-fixture --scenario <name>` reproduces:

- `parallel-join`: required `branch-a` and `branch-b` join into `join` with `max_concurrency = 2`; all complete, `peak_in_flight = 2`.
- `concurrency-bound`: the same two-branch join with `max_concurrency = 1`; all complete, `peak_in_flight = 1`.
- `cancelled`: a blocked worker (`blocked`) is cancelled via the `on_started` hook after its handshake; it is killed/reaped, the dependent `after` is skipped and no evidence is produced.
- `cancel-before-dispatch`: cancellation is already set; ready nodes `a` and `b` are `skipped_cancelled` and zero workers spawn.
- `deadline-expired`: an expired injected-clock deadline fails `late` with `deadline_expired` before any worker spawn.
- `worker-panic`: a panic in a fixture hook is contained as `worker_unavailable`; the dependent `after` is skipped and the workflow fails without hanging.
- `optional-failure`: optional `optional-b` is denied by project policy, required `required-a` completes, join `join` still runs; outcome `completed`.
- `required-failure`: required `required-b` is denied; join `join` is skipped, outcome `failed`, no downstream worker spawns.
- `evidence-mismatch`: worker action does not match `expected_action`; `claim` fails with `missing_evidence` and `after` is skipped.
- `cycle-rejected`: two-node cycle (`a`/`b`) is rejected with `cycle` before any worker spawns.
- `depth-exceeded`: node `deep` at depth 3 with `max_depth = 2` is rejected with `depth_exceeded` before any worker spawns.
- `budget-exhausted`: chain `step-1 → step-2 → step-3` of unit-cost nodes with a two-unit budget; `step-3` is `skipped_budget`.
- `competing-writes`: two isolated writers (`writer-a`, `writer-b`) change `src/lib.rs` differently; the base copy is never passed to a worker and stays unchanged, both distinct candidates exist before temp cleanup and are listed in `conflicts`, outcome `conflict_review_required`.

Every scenario uses disposable temp directories and the existing sandboxed `synapbench-dryrun-worker`; no provider, account, external network or host toolchain call occurs (the worker only attempts its existing loopback denial probe). The CLI requires the package binaries to be built (`cargo build --locked -p synapbench-cli --bins`, as CI does) and fails with a clear error when `synapbench-dryrun-worker` is missing.

## Limitations (carry-forward)

- In-memory single-process fixture: no persisted workflow journal, task identity, leases, stale-lease handling, restart recovery, waiting reasons, retries, fallback or promotion of conflict candidates. The cross-package WP04/WP05 gate still requires exercising those at the WP05 boundary before gate C.
- No approval bindings in this slice; policy `Ask` fails closed as `approval_required`.
- Concurrency was bounded per workflow invocation only in the handoff slice; a shared process-wide worker pool across concurrent workflows is available through `run_workflow_with_pool` and recorded in the [pool contract](pool-contracts.md). Durable leases, waiting reasons and scheduling remain WP05 scope.
- Delegation depth is validated metadata; spawning nested workflows or subagents is not implemented here.
- With `max_concurrency > 1`, a ready node may be dispatched in the same round as a racing required failure whose result has not been received yet; the supplied fixtures use deterministic ordering, and events/counts are deterministic from the final reports rather than from completion arrival order.
