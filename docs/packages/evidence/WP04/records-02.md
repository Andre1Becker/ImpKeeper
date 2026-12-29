# WP04 · Records 02

[Brief](../../WP04-runtime-tools.md)

## Slice — steering and impact gate on task-bound tool dispatch (beta B3)

Recorded under the standing owner approval for beta B3.

### Gap analysis (at `be3f3ea`; `orc` = `crates/impkeeper-orchestrator/src`, `rt` = `crates/impkeeper-runtime/src`)

| Item | State | Evidence |
|---|---|---|
| Steering invalidation beyond the report loop | partial | Only the runner and service loop consult it (`orc/runner.rs:427-461`, `2094`, `2342`, `2463`). Extension worker dispatch (`orc/extensions.rs:433`, spawn at `537`), extension MCP tool call (`orc/extensions.rs:663`, `692`), allowlisted shell tool (`rt/shell.rs:221`, dispatch at `349`/`367`) and file changes (`orc/file_changes.rs:175`) do not. |
| Impact budget beyond the report loop | partial | Runner (`orc/runner.rs:2225`) and file changes (`orc/file_changes.rs:245`) admit it. Extension worker, MCP tool call and shell tool do not. |
| Isolated toolchain and MCP paths | partial | Sandboxed shell worker, extension worker and stdio/loopback MCP fixtures exist (`crates/impkeeper-cli/tests/shell_fixture.rs`, `crates/impkeeper-orchestrator/tests/extension_worker.rs`, `crates/impkeeper-cli/tests/mcp_fixture.rs`); none runs under a task, steering or a budget. |
| CPU/RAM refusal | missing | No rlimit or cgroup code. The manifest declares `max_memory_mb` and `max_runtime_seconds` (`crates/impkeeper-extensions/src/manifest.rs:508`, `975`), and `rt/lib.rs:398-408` spawns without either. |
| Stale leases | partial | Runner, impact admission (`crates/impkeeper-storage/src/impact.rs:203-223`) and file changes check the lease. The extension and shell paths take no lease proof. |

### Objective

Apply the emergency stop, lease proof, steering invalidation and impact budget to the task-bound dispatch of the extension worker, the extension MCP tool call and the allowlisted shell tool. Enforce the declared CPU and memory limits on extension workers. See [ADR 0198](../../../adr/0198-wp04-task-bound-tool-dispatch.md).

### Non-goals

A host toolchain outside the sandbox fixtures, real MCP servers or network, live provider calls, product API or UI routes, migrations, a production caller (C1 wires file changes), and closing WP04 or Gate B.

### Contracts

Orchestrator contract 49 to 50 (task-bound dispatch, refusal of task-scoped requests on the unbound calls). Runtime and extension contracts gain the gated shell call and the worker limits. Schema stays 49.

### Allowed files

`crates/impkeeper-orchestrator/src`, `crates/impkeeper-runtime` and their tests, the orchestrator version constant and its literals, the contract documents above and the indexes.

### Acceptance checks

- A steering record, stale lease or exceeded budget before a worker, MCP or shell dispatch gives a fixed label and no process or server start; the permitted control runs once.
- A steering record that lands after MCP discovery prevents `tools/call`.
- An over-budget dispatch parks the task; the approved dispatch runs once and a replay of its action id is refused.
- A worker over its memory or CPU limit fails closed; the same worker within limits succeeds.

### Result (implementation, fixtures only)

B3 is partial. No production caller uses the three task-bound calls. The ungated versions have no production caller either, so no running path bypasses the gate.

| Item | Result | Still open |
|---|---|---|
| Steering invalidation | Implemented for the task-bound extension worker, MCP call and shell calls. | File changes, MCP health check, browser, dry-run, workflow and unbound shell calls; no production caller. |
| Impact budget | Implemented for the same three calls. | As above; budget configuration stays library-host only. |
| Toolchain and MCP paths | Implemented as fixtures over the sandboxed shell and extension workers, stdio and loopback HTTP MCP. | No host toolchain or real MCP server. |
| CPU/RAM refusal | Implemented for extension workers (`RLIMIT_AS`, `RLIMIT_CPU`). | Shell, MCP server, browser, dry-run and report processes; resident memory; a specific refusal label. |
| Stale leases | Implemented for the three calls; runner, impact and file change checks were present before. | A lease that expires while a tool runs does not stop it. |

Open remainder: a production caller for the three task-bound calls, a host toolchain, a real MCP server and the ungated paths. C1 covers only the Q275 file writes; no later cut row is recorded as owning this remainder.

Tests: `crates/impkeeper-cli/tests/task_dispatch.rs`.

### Budget

One implementation session (cap 4 agent-hours); fixtures only, no live provider calls, no paid services.
