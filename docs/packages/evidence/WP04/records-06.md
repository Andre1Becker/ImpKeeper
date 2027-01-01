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
- Runner and telemetry orchestrator-version rows swept to 58; runtime, extension, product API 35, interface 71 and SQLite schema 51 stay unchanged (the additive `steps` fields are orchestrator-contract binding inputs; no migration, event or route change). The [extension contract](../../../contracts/extension-contracts.md) version stays 7: its workflow and MCP-health paragraphs carry cross-reference wording pointing to orchestrator contract 58 only (no version, schema or event change).
- No new crate or dependency.

### Allowed files

`crates/impkeeper-core/src/lib.rs`; `crates/impkeeper-orchestrator/src/{dispatch.rs,file_changes.rs,extensions.rs,lib.rs}` and `crates/impkeeper-orchestrator/tests/` (contract literals and new fixtures); `crates/impkeeper-storage/src/{file_changes.rs,extensions_workflows.rs}` (additive `steps` binding fields, no schema change); `crates/impkeeper-cli/src/{file_change.rs,orchestrator_fixture.rs}` and `crates/impkeeper-cli/tests/{file_change.rs,orchestrator_fixture.rs}`; contract-version literals in existing tests; `docs/contracts/{orchestrator-contracts.md,runner-contracts.md,telemetry-contracts.md,changelog/orchestrator-contracts.md}`; `docs/adr/{0225-wp04-ungated-dispatch-steering-impact.md,README.md}`; `docs/packages/{WP04-runtime-tools.md,WP05-orchestrator.md,evidence/WP04/records-06.md}`; `docs/work-plan/{beta-dispatch.md,beta-release-ready.md}`; `docs/mvp-task-list.md` if it names this gap.

### Acceptance checks

- Per-item gap analysis table in this proposal and in the result with honest accepted/partial/open status.
- Non-vacuous fixture tests per delivered path: an invalidated steering step refuses with `steering_invalidated` and zero side effect; an empty file-change step binding refuses `task_dispatch_invalid`; stale/expired lease and emergency stop refuse with their labels; over-budget parks with `task_dispatch_impact_wait` and no dispatch/row; a permitted control runs once and an unaffected steered step still runs; a task-scoped unbound MCP health call refuses `task_dispatch_unbound`; a steering-invalidated workflow approval refuses `approval_invalidated`; existing file-change, extension, workflow, shell, browser, dry-run and orchestrator tests stay green.
- Rust gates: `cargo fmt --all --check`, focused tests, strict clippy on touched crates, `docs_links`, workspace test once (contract literal moved), `scripts/check-commits.sh origin/master..HEAD`, `scripts/pre-push.sh --base origin/master`; remote CI recorded.

### Budget

One implementation session (cap 4 agent-hours); fixtures and loopback only; one independent review; no live calls, no paid services, €0 external spend.

## Result

Accepted as a partial slice under the standing owner approval 2027-01-01 (fixture/loopback evidence) for beta B3 continued: proposal `c9d029c6`, implementation `91ebed3f` (`feat(wp04): gate remaining task-scoped dispatch paths`, CI run [53143570483](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53143570483) on `91ebed3f`: checks, commit-policy, desktop and ui all success), review-fix `cb12b022` (`fix(wp04): gate workflow dispatch before approval and admission`, CI run [53146912207](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53146912207) on `cb12b022`: checks, commit-policy, desktop and ui all success), PR #69. Independent review returned block; its findings are applied in `cb12b022` and the acceptance commit (see Review fixes below).

### Per-item result

| Item | Result | Evidence and limits |
|---|---|---|
| 1. File changes (`apply_file_change`, `revert_file_change`) | **accepted** | `FileChangeScope.steps` and CLI `--steps` (comma-separated non-negative unique integers; empty/negative/duplicate/malformed refused by the parser) refuse an empty binding `task_dispatch_invalid` and an invalidated step `steering_invalidated` after stop/version/lease and before impact admission. No approval id exists for file changes. CLI tests cover steering refusal with zero write, an unaffected step control, and malformed/empty `--steps` with zero write. |
| 2. MCP health check (`check_task_extension_mcp_health`) | **accepted** | Task-scoped form behind the gate with one target `mcp_health:<server_id>`, operation `extension_mcp_health`; unbound `check_extension_mcp_health` refuses a task-scoped context `task_dispatch_unbound`. Fixtures cover stop, stale/expired lease, empty steps, steering invalidation, unaffected control, configured-budget admission and same-action replay refusal (`task_dispatch_replayed`), and over-budget park with zero server contact or health row. |
| 3. Workflow node dispatch (`dispatch_extension_workflow_node`) | **accepted partial** | `steps` on `ExtensionWorkflowDispatchRequest`, run-task/lease binding, declaration `extension_workflow:<run_seq>:<node_id>`, invalidated-approval refusal, already-dispatched replay, read-only stop/lease/steering gate before approval evaluation and wait/resume branches, read-only storage preflight before impact admission, and per-attempt action id `extension_workflow_node:run<run_seq>:<sha256(node_id)>:a<attempt>`. Fixtures cover empty steps, expired lease, not-ready, concurrency-limited, skipped-budget and skipped-dependency polling with zero ledger/budget debit, pending-retry re-dispatch with a fresh admitted action, stop-before-approval pinning and stale-lease-refuses-wait-branch pinning. Limit: preflight and dispatch are separate storage calls, so an external concurrent change between them can leave an admitted action un-dispatched (same residual as any admission before a later failing step). |
| 4. Browser (`run_browser`) | **open (recorded limitation)** | No task id or lease proof in `BrowserConfig`; recorded with `file:line` evidence, owned by WP04/WP05. |
| 5. Dry-run (`run_dry_run`) | **open (recorded limitation)** | No task id or lease proof in `DryRunConfig`; recorded with `file:line` evidence, owned by WP04/WP05. |
| 6. Unbound shell / extension worker / MCP tool call | **open (recorded limitation)** | No task id or lease proof on the unbound forms; task-scoped extension contexts already refuse `task_dispatch_unbound`. Owned by WP04/WP05. |
| 7. Check order, labels, declarations | **accepted** | Stop, lease, steering then impact admission; fixed labels; zero side effect on refusal; no double debit on replay/park; workflow gate order pinned by tests. |

### Delivered changes

- `crates/impkeeper-orchestrator/src/dispatch.rs`: shared steering step check helper; task-bound gate order unchanged.
- `crates/impkeeper-orchestrator/src/file_changes.rs`: stored-steering step check on apply/preview/revert after stop/version/lease and before impact admission, plus a note on the redundant pre-transaction scope check in revert.
- `crates/impkeeper-orchestrator/src/extensions.rs`: task-scoped MCP health gate (`check_task_extension_mcp_health`, unbound refusal); workflow dispatch rewrite with read-only gate before approval/wait/resume, storage preflight before admission and per-attempt action id.
- `crates/impkeeper-storage/src/extensions_workflows.rs`: additive `steps` field and read-only `preflight_extension_workflow_node_dispatch` mirroring dispatch eligibility without writes.
- `crates/impkeeper-storage/src/file_changes.rs`: additive `FileChangeScope.steps`.
- `crates/impkeeper-cli/src/file_change.rs`: required `--steps` parser rejecting empty/negative/duplicate/malformed input; unit test for the parser.
- Fixture tests: `crates/impkeeper-orchestrator/tests/{extension_worker.rs,extension_workflow.rs,extension_registry.rs,reversible_file_changes.rs}` and `crates/impkeeper-cli/tests/file_change.rs`.
- Contracts and docs: orchestrator contract 58, changelog row 58, ADR 0225 accepted partial, ADR README row 0225, WP04/WP05 hub links, beta-dispatch B3 row, beta-release-ready next action, `docs/mvp-task-list.md` item 1 remainder; runner and telemetry orchestrator-version rows swept to 58.

### Tests actually run

- `cargo fmt --all --check` — clean on the fix candidate.
- `cargo test --locked -p impkeeper-orchestrator --test extension_workflow` — 11 passed (includes empty steps, expired lease, not-ready/concurrency/skipped zero-debit, budget retry, stop-before-approval and stale-lease-wait-branch pinning tests).
- `cargo test --locked -p impkeeper-orchestrator --test extension_worker` — 18 passed (includes empty steps, expired lease and configured-budget replay for MCP health).
- `cargo test --locked -p impkeeper-orchestrator --test extension_registry --test reversible_file_changes` — 23 and 19 passed.
- `cargo test --locked -p impkeeper-cli --test orchestrator_fixture` — 47 passed.
- `cargo test --locked -p impkeeper-cli --test file_change` — 7 passed (includes malformed/empty `--steps` CLI test); `cargo test --locked -p impkeeper-cli --bin impkeeper file_change::tests::steps_parser_rejects_empty_negative_duplicate_and_malformed` — 1 passed.
- `cargo clippy --locked --all-targets --all-features -p impkeeper-orchestrator -p impkeeper-storage -p impkeeper-cli -- -D warnings` — clean.
- `cargo test --locked -p impkeeper-core --test docs_links` — passed on the acceptance candidate.
- `scripts/check-commits.sh origin/master..HEAD` — passed on the pushed range.
- Remote CI: implementation run 53143570483 on `91ebed3f` (checks, commit-policy, desktop, ui all success); fix run 53146912207 on `cb12b022` (checks, commit-policy, desktop, ui all success); the acceptance docs commit triggers a further run, reported in the delivery report.

### Review fixes

Independent review returned block; applied in `cb12b022` and this acceptance commit: **B1** workflow node dispatch now checks the read-only storage preflight (`preflight_extension_workflow_node_dispatch`) before `admit_task_dispatch`, so non-dispatch outcomes (dependency not ready/skipped, condition, approval wait, run budget, concurrency limit) debit no ledger or budget unit and return the storage outcome without admission; admission runs immediately before the mutating dispatch transaction. The workflow action id includes the attempt (`:a<attempt>`), so a legitimate `pending_retry` re-dispatch gets a fresh admitted action instead of `task_dispatch_replayed`; tests with a configured budget cover `pending_retry`, not-ready, concurrency-limited, skipped-budget and skipped-dependency polling with zero debit. **I1** the read-only stop/lease/steering gate runs before approval evaluation and before the approval wait/reconcile/resume branches, keeping already-dispatched replay as `already_dispatched`; pinning tests cover active stop with an invalidated approval (`emergency_stop_active`, zero state change) and a stale lease on the wait branch (`stale_lease`, zero state change). **I2** this Result section, ADR 0225 status/implementation/review-fix/CI, ADR README row, changelog row 58 with implementation and fix runs, and the extension-contract cross-reference clarification. **M1** CLI `--steps` rejects empty, negative, duplicate and malformed entries with a parser unit test and CLI integration test. **M2** added the note on the redundant revert scope check. **M3** added the missing MCP health (expired lease, empty steps, replay) and workflow (empty steps, expired lease, budget retry, not-ready/concurrency/skipped, stop-before-wait) coverage.

### Open limits

- Browser, dry-run and unbound shell/extension/MCP calls remain without a task scope and ungated; owned by WP04/WP05.
- Workflow preflight and the dispatch transaction are separate storage calls; a concurrent external change between them can admit an action that is not dispatched (residual race, documented in ADR 0225).
- Remaining B3 work (slice 4 CPU/RAM beyond extension workers and mid-run lease expiry), live evidence, WP04/WP05 closure and Gate C stay open.
