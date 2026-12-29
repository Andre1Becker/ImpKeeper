# ADR 0198 — Task-bound tool dispatch and worker resource limits

- Status: accepted 2026-12-29 under the standing owner approval; implemented in `fe810a6`, CI run `52539567560`; beta B3 partial ([evidence](../packages/evidence/WP04/records-02.md#slice--steering-and-impact-gate-on-task-bound-tool-dispatch-beta-b3))
- Decision scope: WP04/WP05 beta B3; orchestrator contract 50. No migration, route, event type or new third-party crate.

## Context

Only the runner consults steering invalidations. Extension workers, extension MCP calls and the shell tool can run for a task without a lease, a steering check or impact admission.

## Decision

- A host binds a dispatch to a task with `TaskDispatch`: lease proof, the checkpoint steps the action depends on and an action id.
- Before the dispatch the orchestrator checks, in order: emergency stop, lease proof, steering (the steps and the request's approval), impact budget. The MCP call repeats the first three after discovery.
- The unbound extension calls refuse a request whose scope names a task (`task_dispatch_unbound`).
- An MCP tool call counts as an external effect, because the server is opaque. Worker and shell calls count as one target.
- An action id that already passed admission is refused (`task_dispatch_replayed`), not dispatched again.
- Extension workers start with `RLIMIT_AS` and `RLIMIT_CPU` from the manifest limits. A limit that cannot be set prevents the start. A declared zero selects the host default (worker cap of 60 CPU seconds, 8192 MiB), never a zero kernel limit.
- The runtime now depends on `libc` directly (already in the lockfile) and sets the limits in an `unsafe` `pre_exec` closure that only calls `getrlimit` and `setrlimit`.

## Consequences

- Without a configured budget there is no impact admission and no replay refusal, as for the runner.
- The limits are per process. `RLIMIT_AS` bounds address space, not resident memory. A breach is reported with the existing worker failure labels.
- Shell, MCP server, browser, dry-run and report processes stay unlimited.

## Rejected alternatives

- Requiring a task on every extension call: host calls outside a task exist and the change would break them without adding a task to check.
- cgroups: needs delegation that an unprivileged service cannot assume.
- New run-row reasons for limit breaches: needs a migration.
