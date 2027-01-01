# ADR 0224 — Headless CLI production caller for task-bound tool dispatch

- Status: proposed (standing owner approval for beta B3 continued, slice 2 of batch 22)
- Decision scope: WP04 lead with WP05; beta B3 continuation; orchestrator contract 57; SQLite schema 51, product API 35 and interface contract 71 unchanged; no migration, route, event type or new crate

## Context

[ADR 0198](0198-wp04-task-bound-tool-dispatch.md) added the task-bound dispatch gate (`run_task_shell`, `run_task_extension_worker`, `call_task_extension_mcp_tool`) with emergency stop, lease proof, steering invalidation and impact budget. Its evidence recorded the open remainder that no production caller invokes the three methods: they were only called by the CLI test fixture `crates/impkeeper-cli/tests/task_dispatch.rs`, so a real host path cannot reach the gate. [ADR 0223](0223-wp01-task-dispatch-effective-autonomy.md) then made `run_task_shell` resolve the stored effective autonomy level, still reachable only from fixture code.

The product has no runner tool loop that dispatches shell, extension worker or extension MCP work; adding one would invent a model-driven tool-loop contract (provider turns, checkpoints, cancellation) that is explicitly outside this batch. The accepted C1 pattern already gives a headless trusted-host CLI caller for the file-change boundary (`impkeeper file-change preview|apply|revert`) that supplies the task scope and lease proof it holds while the task is active.

## Decision

- Add one headless CLI host command, `impkeeper task-dispatch shell|extension-worker|extension-mcp-call`, in `crates/impkeeper-cli/src/task_dispatch.rs`, following the C1 caller shape: the trusted host supplies `--db --project --task --owner --lease-epoch --steps --action-id` plus the operation-specific input. No model or tool text supplies task scope, steps, lease proof or action id.
- The caller opens the state database like the other CLI commands and opens the durable approval store over the same database for approval references (`--approval-id` for shell, `--approval-ref` for extension worker/MCP). The shell command exposes no profile flag: it passes `Profile::Autonomous` in the ignored `ShellConfig.profile` slot of `run_task_shell`, so the stored effective autonomy level remains the sole authority and cannot be widened.
- An optional `--impact-budget <json>` validates and configures the project host policy exactly like `serve --impact-budget`, so over-budget parking and the approved one-time replay refusal are reachable without a library host.
- The host supplies the sandboxed executables and roots (`--worker-program`/`--project-root`, `--mcp-program`/`--mcp-arg` for stdio, or loopback `--mcp-endpoint http://127.0.0.1:<port>/<path>` with a small loopback HTTP POST client). The CLI never picks a command, program or remote host itself; non-loopback endpoints are refused. The shell allowlist, policy evaluation, approval revalidation, impact admission and every gate label stay in the existing boundaries.
- Refusals exit non-zero with `error: task-dispatch refused: <fixed label>` and print no partial result; success prints fixed-key JSON (`ShellReport` or a bounded record with outcome, reason, digests, sizes and worker/MCP metadata).

## Consequences

- Steering invalidation, stale/expired leases, emergency stop and impact-budget parking apply to dispatched shell, extension worker and extension MCP tool work through a real production entry point, proven by loopback/fixture tests.
- The runner tool loop, product API and UI remain non-callers; a real host toolchain, a real MCP server, the remaining ungated paths (slice 3) and CPU/RAM beyond extension workers plus mid-run lease expiry (slice 4) stay open.
- The CLI caller is local/headless only; it adds no route, migration, event or crate, and orchestrator contract 57 records the command shape.
- Passing `Profile::Autonomous` in the ignored slot is deliberate: the production caller has no profile input, so the test proves the stored level cannot be widened rather than testing a caller preference.

## Alternatives rejected

- A runner tool loop or service dispatch hook as the caller: that would invent model-driven tool-loop behavior outside the accepted contract and this batch's scope.
- Taking a `--profile` flag and ignoring it: a dead flag suggests the caller can express a profile; omitting it keeps the stored effective level as the only input.
- A CLI-only budget override embedded in the dispatch call: `--impact-budget` reuses the existing host-policy configuration path (`serve --impact-budget`), keeping the boundary-supplied budget rule of ADR 0151.
- Extracting the fixture protocols into the CLI caller (in-process closure transports only): the CLI needs the real stdio and loopback HTTP transports the orchestrator supports, so it passes the fixture programs/loopback endpoints supplied by the host and test.
