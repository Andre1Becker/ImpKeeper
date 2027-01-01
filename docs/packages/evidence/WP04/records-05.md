# WP04 · Records 05

[Brief](../../WP04-runtime-tools.md)

## Slice proposal — production caller for the task-bound tool dispatch gate (beta B3 continued)

Recorded under the standing owner approval for beta B3 (slice 2 of batch 22), before implementation. Predecessor: [records-02](records-02.md) (beta B3 partial, task-bound gate at orchestrator contract 50), with slice 1 of this batch applying the stored effective autonomy to `run_task_shell` (orchestrator contract 56, [WP01 records-11](../WP01/records-11.md)). Lead brief [WP04](../../WP04-runtime-tools.md), cross-linked from [WP05](../../WP05-orchestrator.md). See [ADR 0224](../../../adr/0224-wp04-task-dispatch-cli-caller.md).

### Gap analysis (at `75e1d3e7`; `orc` = `crates/impkeeper-orchestrator/src`, `cli` = `crates/impkeeper-cli/src`)

| Item | State before | Evidence (`file:line`) | Gap and what this slice builds |
|---|---|---|---|
| 1. Three task-bound gate methods and their callers | **present** (gate methods and gate-only callers) | `Orchestrator::run_task_shell` (`orc/dispatch.rs:161`), `run_task_extension_worker` (`orc/extensions.rs:468`), `call_task_extension_mcp_tool` (`orc/extensions.rs:782`); contract section [Task-bound tool dispatch](../../../contracts/orchestrator-contracts.md#task-bound-tool-dispatch) (line 124); only callers are the CLI test fixture `crates/impkeeper-cli/tests/task_dispatch.rs:304`, `:427`, `:561`, `:1102`; no production caller in `main.rs` (`cli/main.rs:70-250`). | Gate and labels are reused unchanged. Add the production caller surface below. |
| 2. Production host paths that can become the caller | **partial** (C1 headless CLI caller exists for file changes only) | Headless C1 pattern: `impkeeper file-change` (`cli/main.rs:170`, `cli/file_change.rs:280`, contract line 97/106) opens the state database and takes host-supplied `--db --project --task --task-version --owner --lease-epoch`; `serve --impact-budget` configures the project host-policy budget from JSON (`cli/serve.rs:662`, `:889`); the runner's only gated tool is the report tool (`orc/runner.rs:104`, `TOOL_NAME = read_test_report`). No runner tool loop or service route calls the three gate methods. | Build the smallest honest production caller: headless `impkeeper task-dispatch shell\|extension-worker\|extension-mcp-call` in a new `cli/task_dispatch.rs`, following C1's host-supplied task scope and lease proof. The trusted host also supplies the executable/paths (`--worker-program`/`--project-root`, `--mcp-program`/`--mcp-arg` or loopback `--mcp-endpoint`), the approval reference from the durable approval store over the same state database, and an optional `--impact-budget` host-policy budget like `serve`. |
| 3. New work and autonomy | **present** for `run_task_shell`; no regression allowed | `run_task_shell` resolves `effective_autonomy(config.project)` and ignores `ShellConfig.profile` (`orc/dispatch.rs:171-189`); contract line 38 and `:133`; fixture tests `crates/impkeeper-cli/tests/task_dispatch.rs:1114`, `:1239`, `:1340`. Extension worker/MCP have no policy profile decision. | The CLI passes the stored-level path unchanged; it exposes no profile flag and passes `Profile::Autonomous` in the ignored `ShellConfig.profile` slot, so only the stored effective level can narrow or allow the command. Prove through the CLI that a stored `observer` level refuses even with that caller value and that an `autonomous` override allows the next call. |
| 4. Refusal evidence through the production caller | **missing** (refusals are proven in-process only) | Fixture proofs: stale lease and steering (`crates/impkeeper-cli/tests/task_dispatch.rs:573`), expired lease (`:663`), approval steering (`:697`), steering during MCP discovery (`:806`), over-budget park/approve/replay (`:843`), worker/shell budget targets (`:902`). None runs through a production CLI entry point. | Re-prove through the new CLI caller with loopback/fixture binaries: steering-invalidated step and approval, stale and expired lease, emergency stop, over-budget park plus action-id replay refusal, MCP steering record after discovery before `tools/call`, and a permitted control that runs once (sentinel-tracking shell worker, zero worker-run rows / absent MCP server log on refusal). |
| 5. Scope the honest slice | **partial** | Items 1–4 | Deliver the three CLI host commands with loopback/fixture evidence; leave a host toolchain outside the sandbox fixtures, a real MCP server, and the remaining ungated paths (file changes, MCP health check, browser, dry-run, workflow, unbound shell) open for slice 3, and CPU/RAM beyond extension workers plus mid-run lease expiry open for slice 4. |

### Objective

Give `run_task_shell`, `run_task_extension_worker` and `call_task_extension_mcp_tool` one real production caller surface (`impkeeper task-dispatch shell|extension-worker|extension-mcp-call`) that supplies the host-held task scope, lease proof, action id, checkpoint steps and executable/transport, so emergency stop, lease proof, steering invalidation and the impact budget govern dispatched task-bound work, proven with fixture/loopback tests.

### Non-goals

A host toolchain outside the sandbox fixtures, a real external MCP server or network, live provider calls/credentials/paid services, the remaining ungated paths (file changes, MCP health check, browser, dry-run, workflow, unbound shell — slice 3), CPU/RAM limits beyond extension workers and mid-run lease expiry (slice 4), product API or UI routes, live LAN/TLS evidence, packaged installers, WP04/WP05 closure and Gate C. No runner tool loop, no new crate or dependency, no migration.

### Contracts

- [Orchestrator contracts](../../../contracts/orchestrator-contracts.md) 56 to 57 under [ADR 0224](../../../adr/0224-wp04-task-dispatch-cli-caller.md): documents the new headless production caller `impkeeper task-dispatch shell|extension-worker|extension-mcp-call` in the Task-bound tool dispatch section, its host-supplied flags, durable approval store and optional `--impact-budget` host policy, and the fixed refusal labels; gate methods, check order, labels, schema 51 and event set stay unchanged. Changelog row 57.
- [Telemetry contracts](../../../contracts/telemetry-contracts.md) and [runner contracts](../../../contracts/runner-contracts.md) orchestrator-version rows swept to 57. Runner contract, runtime contract, extension contract, product API 35, interface 71 and SQLite schema 51 stay unchanged. No new crate or dependency.

### Allowed files

`crates/impkeeper-core/src/lib.rs`; `crates/impkeeper-cli/src/task_dispatch.rs` (new), `crates/impkeeper-cli/src/main.rs`, `crates/impkeeper-cli/tests/task_dispatch_cli.rs` (new), contract-version literals in existing tests; `docs/contracts/{orchestrator-contracts.md,runner-contracts.md,telemetry-contracts.md,changelog/orchestrator-contracts.md}`; `docs/adr/{0224-wp04-task-dispatch-cli-caller.md,README.md}`; `docs/packages/{WP04-runtime-tools.md,WP05-orchestrator.md,evidence/WP04/records-05.md}`; `docs/work-plan/{beta-dispatch.md,beta-release-ready.md}`; `docs/mvp-task-list.md` (names this gap).

### Acceptance checks

- Per-item gap analysis table in this proposal and in the result with honest accepted/partial status.
- Non-vacuous tests through the production CLI: steering-invalidated step, steering-invalidated approval, stale and expired lease, emergency stop and over-budget park each yield the fixed label and zero process/server start; the permitted control runs once and its action-id replay is refused `task_dispatch_replayed`; an MCP steering record landing after discovery prevents `tools/call`; effective autonomy cannot be widened by the caller (`run_task_shell` still resolves the stored level); existing task-dispatch, shell, extension and runner tests stay green.
- Rust gates: `cargo fmt --all --check`, focused tests, strict clippy on touched crates, `docs_links`, `scripts/check-commits.sh origin/master..HEAD`, `scripts/pre-push.sh --base origin/master`; remote CI recorded.

### Budget

One implementation session (cap 4 agent-hours); fixtures and loopback only; one independent review; no live calls, no paid services, €0 external spend.

## Result

Open — implementation pending (fix/acceptance phase records the result).
