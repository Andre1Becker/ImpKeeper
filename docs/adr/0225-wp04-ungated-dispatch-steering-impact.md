# ADR 0225 — Steering invalidation and impact admission on the remaining task-scoped dispatch paths

- Status: accepted partial (standing owner approval, 2027-01-01; proposal `c9d029c6`, implementation `91ebed3f`, review-fix `cb12b022`, CI runs [53143570483](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53143570483) on `91ebed3f` and [53146912207](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53146912207) on `cb12b022`; beta B3 stays partial/continued).
- Decision scope: WP04/WP05 beta B3; orchestrator contract 58. No migration, new event type, product API/UI route or new crate/dependency.

## Context

After ADR 0198 and ADR 0224 the task-bound shell, extension worker and extension MCP tool call run the emergency stop, lease, steering and impact gate. File changes consult the emergency stop, task version, lease and impact budget but not stored steering invalidations. The MCP health check, workflow node dispatch and the browser, dry-run and unbound shell calls do not all consult the gate. Of those, only file changes, the MCP health check and workflow node dispatch have a task scope the gate can check without inventing task identity; the browser and dry-run configs and the unbound shell/extension/MCP calls carry no task id or lease proof.

## Decision

- File changes bind a host-supplied checkpoint-step list (`FileChangeScope.steps`, CLI `--steps`) and refuse an empty binding `task_dispatch_invalid` and an invalidated step `steering_invalidated` after the existing emergency-stop, task-version and lease checks and before impact admission. File changes consume no WP02 approval, so no approval id is bound.
- The MCP health check gains a task-scoped form `check_task_extension_mcp_health(TaskDispatch, …)` behind the same gate and declaration of one target `mcp_health:<server_id>`; the unbound `check_extension_mcp_health` refuses a context that names a task (`task_dispatch_unbound`).
- Workflow node dispatch gains host-supplied `steps` on `ExtensionWorkflowDispatchRequest`, binds `TaskDispatch` from the run's durable task, owner and lease epoch, declares one target `extension_workflow:<run_seq>:<node_id>`, and runs the read-only stop/lease/steering gate before approval evaluation and before the approval wait/reconcile/resume branches (an already-dispatched node keeps its idempotent replay). A steering-invalidated approval in the supplied authority refuses `approval_invalidated` instead of waiting. A read-only storage preflight reports whether the node is dispatchable and its attempt number before impact admission; a non-dispatch outcome (dependency not ready/skipped, condition, approval wait, run budget, concurrency limit) returns the storage outcome with zero ledger or budget debit, and admission runs immediately before the mutating dispatch transaction.
- Action ids: `<operation>:<action_id>` as in ADR 0198, with `extension_mcp_health:<action_id>` for the health check and `extension_workflow_node:run<run_seq>:<sha256(node_id)>:a<attempt>` for a node (the digest keeps expanded node ids inside the action-id grammar; the attempt suffix gives a legitimate retry a fresh admitted action).
- The browser, dry-run configs and unbound shell/extension/MCP calls stay without a task scope and remain ungated; the limitation is recorded with `file:line` evidence and owned by WP04/WP05.

## Consequences

- Check order stays emergency stop, lease, steering, then impact admission; refusals have fixed labels and no side effect (no file write or intent, no server start or health row, no node attempt or budget debit).
- No budget bound, risk tier or policy rule is widened and no new risk-tier semantics are added.
- The file-change CLI caller now requires `--steps` (comma-separated non-negative unique integers); callers that cannot supply checkpoint steps fail closed.
- `ExtensionWorkflowDispatchRequest` gains the additive `steps` field; storage ignores it and rechecks its own lease fence as before. Storage gains the read-only `preflight_extension_workflow_node_dispatch` used by the orchestrator before impact admission; the dispatch transaction still rechecks every fence, so a concurrent change between preflight and dispatch leaves the admitted action un-dispatched (the same residual as any admission before a later failing step).

## Rejected alternatives

- Refusing every file change after any steering record: steering is targeted and leaves unaffected steps valid; a blanket refusal would change steering semantics instead of consulting it.
- Inventing a task id, lease proof or step binding for browser, dry-run and unbound calls: the host has no claimed task for those calls, and inventing one would grant authority that does not exist.
- A new risk tier or wider budget for the new path declarations: no new product policy was decided.
