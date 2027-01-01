# ADR 0230 — Task scope and dispatch gate for browser, dry-run and unbound callers

- Status: proposed 2027-01-01 under the standing owner approval for beta B3 remainder (slice 4 of batch 23; fixture evidence), recorded in [WP04 records-11](../packages/evidence/WP04/records-11.md).
- Decision scope: WP04/WP05 beta B3; orchestrator contract 62; browser and dry-run contracts 4. No migration, route, event type, new crate or dependency.

## Context

The task dispatch gate (ADR 0198, 0223, 0224, 0225, 0226) covers shell, extension worker, task-scoped MCP health/call, file changes and workflow node dispatch, and the headless `impkeeper task-dispatch` caller exposes the shell, extension worker and MCP paths. The browser and dry-run runtime plans (`run_browser`, `run_dry_run`) are invoked only from fixture CLI scenarios and tests with a policy engine and cancellation closure: they carry no task id, lease proof, step binding or impact declaration, so emergency stop, lease validity, steering invalidation and impact budgets never reach them, and a lease that expires while their worker runs does not stop it.

## Decision

- Add one additive fail-closed gate seam per runtime plan: `run_browser_gated` and `run_dry_run_gated`. The gate closure runs per step after the cancellation, deadline, operation/canonical, policy and missing-approval checks and before any approval revalidation or consumption and before any spawn; `Err(label)` denies that step with the fixed label (`tool_denied`, plan stopped), and `run_browser`/`run_dry_run` delegate with an always-allow gate so their behavior is unchanged.
- `Orchestrator::run_task_browser` and `Orchestrator::run_task_dry_run` take a host-supplied `TaskDispatch` (task id, lease proof, non-empty checkpoint steps, action id) beside the typed plan, the policy engine and the runtime config. Model or tool text never supplies any of these fields.
- Both resolve the project's stored effective autonomy level at each call like the shell path (ADR 0223): `config.profile` is ignored so a caller cannot widen the level, and an unreadable or unknown level refuses `autonomy_unavailable` before cancellation, deadline, policy, approval, gate or spawn.
- Per dispatched step the gate runs in the shell order: emergency stop, lease (`lease_not_found`, `stale_lease`, `lease_expired`), steering (`task_dispatch_invalid` for empty steps, `approval_invalidated`, `steering_invalidated`), the presented approval binding (a scope of another task refuses `task_dispatch_scope`; `approval_invalid`/`approval_required`/`approval_consumed` state checks as for shell; a browser upload without a presented approval refuses `approval_invalid`) and impact admission last.
- The impact declaration is one target per step — `browser:<host>` for browser steps with the step's canonical browser operation (`browser_navigate`, `browser_login`, `browser_upload`, `browser_download`) and `external_effect: true` for uploads, `dry_run:<tool>` for dry-run steps with the step's policy operation — and the admitted action id is `<operation>:<action_id>:s<index>` per step, so a multi-step plan admits one effect per step and a replayed step refuses `task_dispatch_replayed`.
- The task-scoped calls capture the dispatch lease expiry after each step gate and pass a lease-watch cancellation closure into the plan (caller cancellation or clock at/after expiry). A lease that expires while a browser or dry-run worker runs stops and reaps it at the next 5 ms supervisor poll; the report ends `cancelled` with `denial_reason = "lease_expired"` and no completion evidence. The honest bound stays stop and refusal at the next safe point.
- The unbound boundary is explicit: `run_browser` and `run_dry_run` keep policy-only signatures without any task id or lease proof and stay reachable only from fixture callers; unbound `run_extension_worker`, `check_extension_mcp_health` and `call_extension_mcp_tool` keep refusing a task-scoped context `task_dispatch_unbound`.
- `impkeeper task-dispatch browser|dry-run` adds the two headless production-caller subcommands with the shared host-supplied scope/lease/steps/action-id flags, optional `--impact-budget`, the durable approval store over the state database, fixed-key JSON on success and `task-dispatch refused: <label>` on refusal.

## Consequences

- Browser and dry-run plans dispatched for a claimed task are governed by the same emergency stop, lease, steering and impact-budget gate as the other task-bound tool calls, and a lease expiry stops their worker mid-run.
- The browser and dry-run contract versions bump to 4 for the additive gated seam; the orchestrator contract bumps to 62 for the two methods and two CLI subcommands. Gate order, fixed labels, schema 51, product API 35, interface 71 and the event set are unchanged.
- Unbound library callers stay policy-only by design and cannot obtain task-scoped authority; the CLI paths are fixture/loopback evidence only. Runner tool loop, product API/UI callers, live evidence (B5/C5/C7/C8/U9), WP04/WP05 closure and Gate C stay open.

## Rejected alternatives

- Adding a task-scoped signature to the unbound runtime functions: they are policy-only library entry points used by fixture scenarios; a task-aware overload would widen their authority without a host lease proof and confuse the boundary.
- Admitting the whole plan once before the first step: a later step denied by policy or wait would consume the action id and budget, and a multi-step plan could not report one admission per effect.
- Duplicating browser approval scope matching in the orchestrator: the runtime keeps scope-hash and high-assurance revalidation; the gate only checks the task binding and the fixed approval state labels, as the shell gate does.
