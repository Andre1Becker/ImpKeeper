# ADR 0225 — Steering invalidation and impact admission on the remaining task-scoped dispatch paths

- Status: accepted 2027-01-01 under the standing owner approval; proposal recorded in [WP04 records-06](../packages/evidence/WP04/records-06.md); beta B3 continued.
- Decision scope: WP04/WP05 beta B3; orchestrator contract 58. No migration, new event type, product API/UI route or new crate/dependency.

## Context

After ADR 0198 and ADR 0224 the task-bound shell, extension worker and extension MCP tool call run the emergency stop, lease, steering and impact gate. File changes consult the emergency stop, task version, lease and impact budget but not stored steering invalidations. The MCP health check, workflow node dispatch and the browser, dry-run and unbound shell calls do not all consult the gate. Of those, only file changes, the MCP health check and workflow node dispatch have a task scope the gate can check without inventing task identity; the browser and dry-run configs and the unbound shell/extension/MCP calls carry no task id or lease proof.

## Decision

- File changes bind a host-supplied checkpoint-step list (`FileChangeScope.steps`, CLI `--steps`) and refuse an empty binding `task_dispatch_invalid` and an invalidated step `steering_invalidated` after the existing emergency-stop, task-version and lease checks and before impact admission. File changes consume no WP02 approval, so no approval id is bound.
- The MCP health check gains a task-scoped form `check_task_extension_mcp_health(TaskDispatch, …)` behind the same gate and declaration of one target `mcp_health:<server_id>`; the unbound `check_extension_mcp_health` refuses a context that names a task (`task_dispatch_unbound`).
- Workflow node dispatch gains host-supplied `steps` on `ExtensionWorkflowDispatchRequest`, binds `TaskDispatch` from the run's durable task, owner and lease epoch, declares one target `extension_workflow:<run_seq>:<node_id>`, and runs the gate before the storage dispatch transaction (an already-dispatched node keeps its idempotent replay). A steering-invalidated approval in the supplied authority refuses `approval_invalidated` instead of waiting.
- Action ids: `<operation>:<action_id>` as in ADR 0198, with `extension_mcp_health:<action_id>` for the health check and `extension_workflow_node:run<run_seq>:<sha256(node_id)>` for a node (the digest keeps expanded node ids inside the action-id grammar).
- The browser, dry-run configs and unbound shell/extension/MCP calls stay without a task scope and remain ungated; the limitation is recorded with `file:line` evidence and owned by WP04/WP05.

## Consequences

- Check order stays emergency stop, lease, steering, then impact admission; refusals have fixed labels and no side effect (no file write or intent, no server start or health row, no node attempt or budget debit).
- No budget bound, risk tier or policy rule is widened and no new risk-tier semantics are added.
- The file-change CLI caller now requires `--steps`; callers that cannot supply checkpoint steps fail closed.
- `ExtensionWorkflowDispatchRequest` gains the additive `steps` field; storage ignores it and rechecks its own lease fence as before.

## Rejected alternatives

- Refusing every file change after any steering record: steering is targeted and leaves unaffected steps valid; a blanket refusal would change steering semantics instead of consulting it.
- Inventing a task id, lease proof or step binding for browser, dry-run and unbound calls: the host has no claimed task for those calls, and inventing one would grant authority that does not exist.
- A new risk tier or wider budget for the new path declarations: no new product policy was decided.
