# ADR 0226 — Remaining worker resource limits and mid-run lease expiry

- Status: accepted partial 2027-01-01 under the standing owner approval for beta B3 remainder (slice 4 of batch 22; fixture/loopback evidence); implementation `4dcb4aa7` (CI run [53157041099](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53157041099)), review-fixes `cb938b36` and `21fafd42` (CI run [53161395965](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53161395965) on `21fafd42`), recorded in [WP04 records-07](../packages/evidence/WP04/records-07.md).
- Decision scope: WP04/WP05 beta B3; orchestrator contract 59; shell/dry-run/browser/pool contracts 2. No migration, route, event type, new crate or dependency.

## Context

Extension workers already run under `RLIMIT_AS`/`RLIMIT_CPU` from manifest limits with zero mapped to the host defaults (ADR 0198). Shell, MCP stdio server, browser, dry-run, report, pool and workflow workers still spawn without either limit, and a resource breach only surfaces as a generic worker failure. A task-bound tool dispatch checks the lease before starting and once after MCP discovery, but a lease that expires while a worker runs does not stop it.

## Decision

- `ProcessSpec` carries an optional `WorkerLimits` override; `McpClientSpec` carries an optional `WorkerLimits` override for a stdio server. Absent or zero fields select the host defaults (60 CPU seconds, 8192 MiB address space); a zero is never a zero kernel limit. The explicit `run_limited_process_worker` entry keeps its raw explicit-limit behavior.
- Every supervised process worker (shell, browser, dry-run, report, pool, workflow, MCP stdio) sets `RLIMIT_AS` and `RLIMIT_CPU` in the child before `exec`, never above an existing hard limit. A limit that cannot be set prevents the start.
- A limited worker that is terminated by `SIGXCPU`/`SIGKILL`, or that exits with the documented fixture allocation-failure code 125, ends as `WorkerOutcome::ResourceLimitExceeded` (or `McpError::ResourceLimitExceeded` for a stdio MCP server) and maps to the fixed refusal label `resource_limit_exceeded` in shell, browser, dry-run, report and pool/workflow outcomes. The extension worker run row keeps `worker_failed` and the extension MCP wrapper keeps `mcp_failed` because those fixed label sets are contract 7 and need no migration.
- Task-bound shell, extension worker and task-scoped MCP clients capture the dispatch lease expiry after the gate and pass a lease-watch cancellation closure (caller cancellation OR clock at/after expiry) into the supervisor/client. Shutting down or killing at the next supervisor poll is the honest, fixture-provable bound; no OS-level kill guarantee and no resident-memory accounting are claimed.
- Shell reports `lease_expired` when the mid-run watch fired; extension worker and extension MCP records remain `cancelled`/`worker_cancelled` or `mcp_cancelled` because their reason sets are fixed, and callers observe the worker/service stop and the refused effect. The MCP discovery recheck continues to return the gate label before `tools/call`.

## Consequences

- Resource limits are per process and cover address space, not resident memory. The pool snapshot gains `resource_limit_exceeded` and the derived event `worker_resource_limit_exceeded`.
- The remaining worker limits use the shared host default; there is no per-project policy override.
- The fixture workers gain explicit burn and allocation failure controls for tests; no real host toolchain or external MCP server is added.
- Mid-run lease expiry stops a running shell or extension worker at the next supervision poll and refuses an MCP `tools/call` after discovery; an already-sent MCP request is cancelled/closed, not undone.

## Rejected alternatives

- cgroups for resident memory: delegation is not available to an unprivileged service.
- New extension run-row reasons for resource breaches: fixed label sets and no migration.
- Cancelling a worker from a separate lease-monitor thread: the supervisor's injected-clock poll loop is already deterministic in fixtures and keeps kill/reap ownership in one place.
