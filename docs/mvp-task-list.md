# MVP task list

Current-only working list for the path to the first MVP demonstration. It tracks the **MVP demonstration** gate only — not full package closures, Gate B–E exits or later items (those stay in the [roadmap](roadmap.md) and [work plan](work-plan.md)). Last updated: 2026-12-21.

**MVP definition:** the work-plan MVP acceptance scenario — recover a coding task remotely: task in project A shown live in the UI, real provider route A with an approved read-only tool call and evidence-backed answer, close UI and restart the service after the checkpoint, inject a documented quota error at the adapter boundary and resume the same task through authorized provider B without repeating the completed call, optionally deny fallback and verify waiting without spending, second LAN device authenticates over TLS, reconnects and replays without lost progress, deny anonymous/revoked clients, disconnect the remote browser while progress continues; recorded reproducible fixture, expected answer, redacted trace, restart procedure, denial results and usage report. Both providers need authorized live smoke evidence. A localhost-only demonstration cannot pass the gate. See [work plan](work-plan.md#mvp-acceptance-scenario--recover-a-coding-task-remotely) and [Round 20](round-20-decisions.md).

## Already available (fixture-backed unless noted)

- WP02 security, vault, approvals, broker, remote TLS boundary and product-API server binding.
- WP03 provider adapters, live HTTPS transport and live-smoke command; completed live smoke runs: DeepSeek API key (2026-12-20) and the experimental OpenAI Codex / Anthropic Claude Code subscription routes (2026-12-21, plan quota only) — see [WP03 brief](packages/WP03-provider-adapters.md).
- WP04 tool registry, policy-mediated tool dispatch, streaming fixture loop and report fixtures.
- WP05 persistent queue, leases, checkpoints, journal, recovery, controls, delegation, handover and failover adoption; WP06 failover engine and handover; WP08 project-isolation boundary; WP09 extension management slices; WP12 Workbench shell; WP13 read-only product API with task list/detail and SSE replay stream.
- No runnable end-to-end service exists yet: the CLI exposes fixture commands, `live-smoke` and migrations only, and there is no `serve`/`run` product command; the WP04 agent loop is fixture-backed and the WP04↔WP05 persistence/orchestration integration is open.

## Necessary tasks (dependency order)

1. **Finish the in-progress WP05 drift slice (Round 22 Q276) — done 2026-12-21.** Implementation, acceptance record and passing remote CI run 50822104881 on `49fedab` are recorded in the [WP05 brief](packages/WP05-orchestrator.md).
2. **Build the end-to-end runner / headless service.** Largest gap: one executable service that wires real provider transport/adapters, tool dispatch, WP02 policy/approvals/broker/vault and WP05 tasks/leases/checkpoints/journal/recovery together (WP04↔WP05 integration, WP05 live worker enforcement). Today only fixture loops and `live-smoke` exist; no `serve`/`run` command. First slice accepted 2026-12-21: the headless single-task runner `synapbench run` on a loopback provider route with WP02 approval/policy, WP04 report worker, WP05 lease/checkpoints/journal and confirmed completion in the [WP05 brief](packages/WP05-orchestrator.md#accepted-slice--headless-task-runner-durable-single-task-execution) (ADR 0090, runner contract 1, remote CI 50832498870 on `d28b9ab`). Still open for this item: long-running service loop, live HTTPS route with vault/broker credentials, restart recovery of uncertain effects, failover, isolation proof and the product-API integration.
3. **Real read-only "read test report" tool.** File/report reader over a real fixture project instead of `include_bytes`, with WP02 path/project policy, denied access to project B, evidence binding and citation verification against the expected line.
4. **Persistent execution and restart recovery in the service.** Kill the process after a checkpoint, restart, resume without repeating the completed tool call (lease, heartbeat, journal reconciliation end-to-end, not fixture-only). Slice proposed 2026-12-21: [restart recovery in the headless runner](packages/WP05-orchestrator.md#next-slice--restart-recovery-in-the-headless-runner) (first slice).
5. **Failover in the real path.** Documented quota-error injection at the adapter boundary, fallback denial with wait-without-spend, route switch to provider B through the accepted handover, completed call never repeated, injected failure labelled separately from live evidence.
6. **Project isolation and canary proof in the live flow.** Project-B denial with no I/O; no canary in model input, events, exports, SQLite/WAL bytes; redaction fail-closed.
7. **WP13 write/control routes.** Task submit, approval inbox and decision, pause/resume/stop/cancel/emergency stop/release and steering over the WP02 authority boundary with fresh reauthentication (only the read-only product API v1 exists).
8. **WP12/WP13 live UI binding.** Bind the Workbench shell to the product API/SSE instead of fixture replay: live task list/activity stream, reconnect/replay, draft retention, second-device view.
9. **Remote/TLS boundary as a service.** LAN TLS configuration with certificate, enrollment/login, session cookie, revocation closing active streams, anonymous/revoked refusals; second-device setup runbook.
10. **WP10 minimal trace and usage report.** WP10 is not started (no brief): a minimal task/event trace plus usage report (tokens and cost or plan quota) over the existing ledger; create the WP10 brief/slice for the MVP portion.
11. **WP09 local management check on the real service.** The [work plan](work-plan/extensions-migration.md) marks local management (install a local skill disabled, inspect requests, activate for project A, load on demand, disable) as an MVP requirement; run it against the real service, not only fixtures.
12. **Reproducible demo fixture and runbook.** Fixture project with a failing test and expected line; procedure for start/stop/restart, TLS second device, denials, redacted trace and usage report; evidence stored separately as fixture vs live.
13. **Confirm live prerequisites.** DeepSeek model id and price snapshot; refresh subscription smoke runs if needed (one per UTC day); provide the second LAN device.
14. **Acceptance evidence.** Fresh independent agent review before the demo, owner manual checks on the Linux desktop (Linux-first packaging where the run needs it), then execute and document the MVP demonstration with real evidence.

## Not MVP-blocking (after the MVP)

- Round 22 P0 package-closure slices Q277 (resource arbitration), Q279 (impact budget), Q275 (checkpoint fork), Q278 (data classes and disclosure profiles).
- Full WP10 analytics, WP11 adaptive router, WP14 self-optimization, WP15 release/integration (end-to-end scenarios, independent reviews, packaging, upgrade/restore, Hermes migration).
- Packaged installers, Gate B–E exits, full package closures and the remaining WP16/WP17 work.
