# WP04 · Records 06

[Brief](../../WP04-runtime-tools.md) · [Previous](records-05.md)

## Slice proposal — steering invalidation and impact budget on the remaining task-scoped dispatch paths (beta B3 continued)

Recorded under the standing owner approval for beta B3 (slice 3 of batch 22), before implementation. Predecessors: [records-02](records-02.md) (task-bound gate, contract 50), [records-05](records-05.md) (headless CLI caller, contract 57) and [WP01 records-11](../WP01/records-11.md) (effective autonomy on `run_task_shell`). Lead brief [WP04](../../WP04-runtime-tools.md), cross-linked from [WP05](../../WP05-orchestrator.md). See [ADR 0225](../../../adr/0225-wp04-ungated-dispatch-steering-impact.md).

### Gap analysis (at `2fa03ed5`; `orc` = `crates/impkeeper-orchestrator/src`, `rt` = `crates/impkeeper-runtime/src`, `st` = `crates/impkeeper-storage/src`)

| Item | State before | Evidence (`file:line`) | Task scope? | What this slice builds or records |
|---|---|---|---|---|
| 1. File changes (`apply_file_change`, `revert_file_change`) | **partial**: stop, version, lease and impact checked; steering missing | `orc/file_changes.rs:322`, `:452`; scope checks `st/file_changes.rs:130-169`; impact admission `orc/file_changes.rs:385-408`; `FileChangeScope` `st/file_changes.rs:21-26` has no step binding; preview `orc/file_changes.rs:186`. | yes (`project_id`, `task_id`, `expected_version`, `proof`) | Add host-supplied `FileChangeScope.steps` and CLI `--steps`; refuse empty binding `task_dispatch_invalid` and invalidated step `steering_invalidated` after stop/version/lease and before impact admission. No approval id exists for file changes. |
| 2. MCP health check (`check_extension_mcp_health`) | **missing**: no stop, lease, steering or impact gate | `orc/extensions.rs:705-755`; request `ExtensionMcpAccessRequest.context` carries optional `task_id` (`st/extensions.rs:1220-1227`); `prepare_extension_mcp_health` `st/extensions.rs:5665-5673`; no task-scoped form; unbound call accepts a task context. | yes (optional task context, host can bind a claim) | Add `check_task_extension_mcp_health(TaskDispatch, …)` behind the gate with one target `mcp_health:<server_id>`, operation `extension_mcp_health`; unbound call refuses task-scoped context `task_dispatch_unbound`. |
| 3. Workflow node dispatch (`dispatch_extension_workflow_node`) | **partial**: storage lease/version fence and authority approval wait; stop, steering steps and impact budget missing; steering-invalidated approval only waits | `orc/extensions.rs:1216-1388`; storage lease fence `st/extensions_workflows.rs:1652-1679`; `workflow_approval_cleared` `orc/extensions.rs:1021-1046`; request `st/extensions_workflows.rs:140-151` has no steps; storage dispatch `st/extensions_workflows.rs:1612`. | yes (run's durable `task_id`, `owner`, `lease_epoch`, `expected_task_version`) | Add `steps` to the request, bind `TaskDispatch`, declare one target `extension_workflow:<run_seq>:<node_id>`, run the gate before the storage dispatch (skip the impact admission for an already-dispatched replay), and refuse a steering-invalidated approval `approval_invalidated`. |
| 4. Browser (`run_browser`) | **missing** | `rt/browser.rs:227`; `BrowserConfig` `rt/browser.rs:66-78` has only profile/project, no task id or lease; only callers are the CLI fixture `crates/impkeeper-cli/src/browser_fixture.rs:267`, `:436`, …; no orchestrator wrapper. | no | Record limitation with evidence; no change (owner WP04/WP05). |
| 5. Dry-run (`run_dry_run`) | **missing** | `rt/dryrun.rs:125`; `DryRunConfig` `rt/dryrun.rs:38-46` has only profile/project; only callers are `crates/impkeeper-cli/src/dry_run.rs:277`, `:398`, …; no orchestrator wrapper. | no | Record limitation with evidence; no change (owner WP04/WP05). |
| 6. Unbound shell / extension worker / MCP tool call | **partial**: task-scoped extension contexts already refused `task_dispatch_unbound`; no task scope exists on the calls themselves | `rt/shell.rs:223` (`ShellConfig` `:47-54` project/profile only); `orc/extensions.rs:438-451`, `:761-772` refuse task contexts; task-bound forms `orc/dispatch.rs:161`, `orc/extensions.rs:468`, `:782`. | no (the unbound forms have no task id or lease proof) | Record limitation with evidence; no gate added (owner WP04/WP05). |
| 7. Check order, labels, declarations | **present** for the three task-bound calls | `orc/dispatch.rs:70-153`; contract [Task-bound tool dispatch](../../../contracts/orchestrator-contracts.md#task-bound-tool-dispatch). | — | Reuse the same order (stop, lease, steering, impact), labels (`emergency_stop_*`, `lease_not_found`/`stale_lease`/`lease_expired`, `task_dispatch_invalid`, `steering_invalidated`, `approval_invalidated`, `task_dispatch_impact_wait`, `task_dispatch_replayed`), zero side effect on refusal and no double side effect on replay/park. |

### Objective

Extend steering invalidation (invalidated steps and approvals), lease proof and the configured per-task impact budget to the remaining dispatch paths that have a task scope (file changes, MCP health check and workflow node dispatch), with fixed refusal labels and zero side effect on refusal; record the browser, dry-run and unbound shell/extension/MCP calls honestly as without a task scope.

### Non-goals

CPU/RAM limits for shell/MCP/browser/dry-run/report and mid-run lease expiry (slice 4), inventing task identity, lease proof or step bindings for browser, dry-run or unbound calls, a host toolchain, a real external MCP server or network, live provider calls/credentials/paid services, new risk-tier semantics or widened budget/policy, product API/UI routes, migrations, live LAN/TLS evidence, packaged installers, WP04/WP05 closure and Gate C.

### Contracts

- [Orchestrator contracts](../../../contracts/orchestrator-contracts.md) 57 to 58 under [ADR 0225](../../../adr/0225-wp04-ungated-dispatch-steering-impact.md): file-change steering binding and labels, task-scoped MCP health gate, workflow node gate (steps, declaration, invalidated-approval refusal), unbound health refusal, and the updated carry-forward limitation naming browser, dry-run and unbound shell/extension/MCP as without a task scope. Changelog row 58.
- Runner and telemetry orchestrator-version rows swept to 58; runtime, extension, product API 35, interface 71 and SQLite schema 51 stay unchanged (the additive `steps` fields are orchestrator-contract binding inputs; no migration, event or route change).
- No new crate or dependency.

### Allowed files

`crates/impkeeper-core/src/lib.rs`; `crates/impkeeper-orchestrator/src/{dispatch.rs,file_changes.rs,extensions.rs,lib.rs}` and `crates/impkeeper-orchestrator/tests/` (contract literals and new fixtures); `crates/impkeeper-storage/src/{file_changes.rs,extensions_workflows.rs}` (additive `steps` binding fields, no schema change); `crates/impkeeper-cli/src/{file_change.rs,orchestrator_fixture.rs}` and `crates/impkeeper-cli/tests/{file_change.rs,orchestrator_fixture.rs}`; contract-version literals in existing tests; `docs/contracts/{orchestrator-contracts.md,runner-contracts.md,telemetry-contracts.md,changelog/orchestrator-contracts.md}`; `docs/adr/{0225-wp04-ungated-dispatch-steering-impact.md,README.md}`; `docs/packages/{WP04-runtime-tools.md,WP05-orchestrator.md,evidence/WP04/records-06.md}`; `docs/work-plan/{beta-dispatch.md,beta-release-ready.md}`; `docs/mvp-task-list.md` if it names this gap.

### Acceptance checks

- Per-item gap analysis table in this proposal and in the result with honest accepted/partial/open status.
- Non-vacuous fixture tests per delivered path: an invalidated steering step refuses with `steering_invalidated` and zero side effect; an empty file-change step binding refuses `task_dispatch_invalid`; stale/expired lease and emergency stop refuse with their labels; over-budget parks with `task_dispatch_impact_wait` and no dispatch/row; a permitted control runs once and an unaffected steered step still runs; a task-scoped unbound MCP health call refuses `task_dispatch_unbound`; a steering-invalidated workflow approval refuses `approval_invalidated`; existing file-change, extension, workflow, shell, browser, dry-run and orchestrator tests stay green.
- Rust gates: `cargo fmt --all --check`, focused tests, strict clippy on touched crates, `docs_links`, workspace test once (contract literal moved), `scripts/check-commits.sh origin/master..HEAD`, `scripts/pre-push.sh --base origin/master`; remote CI recorded.

### Budget

One implementation session (cap 4 agent-hours); fixtures and loopback only; one independent review; no live calls, no paid services, €0 external spend.
