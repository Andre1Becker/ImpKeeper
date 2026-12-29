# Scope and budget

[WP04-runtime-tools](../WP04-runtime-tools.md)

## Objective and non-goals

Build the streaming agent loop and policy-mediated tool execution defined by the [project brief](../../agent-harness-project-brief.md) and [work plan](../../work-plan.md). In the first slice, a fixture provider requests one read-only tool for a saved test report. The runtime returns an evidence-backed answer citing the failing test and source line. A second project's report stays unread and out of model input, event history and exports. The full package adds MCP and isolated shell, browser and file operations, plus coding and smart-home dry runs.

This brief does not authorize live model calls, real accounts, production or physical device access, arbitrary host execution, remote deployment, spending or schedules. Provider selection/fallback and quota reservations belong to WP06; persistent tasks, scheduling, process restart, effect reconciliation and the full delegation lifecycle belong to WP05. The WP04 fixture is not the remotely recovered, two-live-provider MVP scenario. Extension installation/activation stays WP09 and product UI stays WP12/WP13. MCP serving remains disabled.

## Scope

- Proposed implementation paths: a `crates/impkeeper-runtime/` crate; minimal wiring in `impkeeper-core`, `impkeeper-security`, `impkeeper-providers`, `impkeeper-cli` and `impkeeper-fixture`; workspace manifest/lockfile and synthetic data under `fixtures/`. No storage migration unless separately scoped and reviewed. Do not weaken existing policies or change completed package result records.
- Record agreed interfaces in `docs/contracts/runtime-contracts.md` before parallel implementation. Record significant design trade-offs under `docs/adr/`. Extend `scripts/` and `.github/workflows/ci.yml` only for reproducible WP04 gates; keep default CI live-call-free.
- Permitted tools after approval: local Rust/Git toolchain and existing CI gates; fake clocks; generated certificates; disposable project roots, isolated subprocesses, browser profiles and loopback fixtures; public versioned specifications; pinned build dependencies subject to existing license and dependency policy. No real credentials or devices, unrelated MCP servers, external transfers or elevated execution.

Agree these contracts before parallel implementation:

1. **Run lifecycle:** project/task identity, one eligible configured provider route per run, bounded turns, call count, bytes and time; explicit completed, cancelled, failed and waiting outcomes. Provider stop is not task success; completion requires verified evidence. No implicit retry, fallback or repeat of an uncertain action.
2. **Tool dispatch:** a versioned registry of typed arguments and structured results, canonical target and operation, identity-bound policy and approval, credential references only, scope revalidation at dispatch, cancellation propagation and redacted events. Provider and tool content is untrusted data and cannot grant authority. Incomplete stream fragments cannot dispatch a tool.
3. **Worker and MCP boundaries:** per-tool isolation, bounded results and lifecycle; explicitly scoped transports, process/endpoint identity, brokered authentication, lazy connect, version negotiation and bounded schema validation. Keep dependencies and server permissions project-scoped; no implicit network or credential inheritance.
4. **WP05 handoff:** agree typed dependency and evidence results, delegation limits and the isolated-write/conflict boundary before integrating. WP04 must not implement an independent scheduler or claim durable recovery.

## Budget

Proposed cap: up to 4 agent-hours for the first read-only slice and 16 agent-hours total, including implementation, fixtures and review. €0 external spend; no live calls. Stop for owner review before exceeding either cap or widening access. Record wall time and any available token usage separately from this estimate; report unavailable usage as unmeasured.
