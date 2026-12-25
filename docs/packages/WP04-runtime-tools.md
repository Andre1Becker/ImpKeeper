# WP04 — Runtime and tools

- Status: Complete (fixture scope). Open remainder: Real toolchain execution beyond fixtures; WP05 integration for dispatch paths other than the runner and service loop, including steering invalidation checks (runner path done fixture-backed, ADR 0140/0141); live smoke evidence. The full status history and per-slice evidence are in the [slice evidence](evidence/WP04-runtime-tools-slices.md#status-history).
- Dependencies: WP01 [foundation contracts](../contracts/foundation-contracts.md), WP02 [security contracts](../contracts/security-contracts.md), WP03 [provider contracts](../contracts/provider-contracts.md) (all complete)
- Reviewer: owner for scope and close-out; independent review of the tool dispatch and data-flow boundary before close-out

## Objective and non-goals

Build the streaming agent loop and policy-mediated tool execution defined by the [project brief](../agent-harness-project-brief.md) and [work plan](../work-plan.md). In the first slice, a fixture provider requests one read-only tool for a saved test report. The runtime returns an evidence-backed answer citing the failing test and source line. A second project's report stays unread and out of model input, event history and exports. The full package adds MCP and isolated shell, browser and file operations, plus coding and smart-home dry runs.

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

## Acceptance tests

| Slice | Requirement and observable fixture evidence |
|---|---|
| First read-only slice | Run the agent loop through the fixture CLI: stream a provider request, dispatch exactly one permitted report read, return a final answer checked against the fixture's failing test and line, and verify redacted event order. Prove a denied cross-project read performs no I/O on the denied target and its canary is absent from model input, events and exports. A model success claim without matching evidence must fail ([work plan](../work-plan.md), [Round 5](../round-5-decisions.md) Q65/Q73). |
| Runtime safety | Exercise provider 429, exhausted quota, unknown reset, provider/tool timeout, partial stream, malformed response, and cancellation before and during dispatch. Assert deterministic time, bounded calls, no tool execution from incomplete frames, no subsequent dispatch after cancellation, no false success and no automatic fallback. Test a changed target after approval, revoked grants, unrelated credential references, locked-vault wait without polling and missing isolation failing closed ([work plan](../work-plan.md), [Round 4](../round-4-decisions.md)). |
| MCP, browser and tool safety | Record the versioned MCP specification before implementation. Use isolated stdio and Streamable HTTP fixtures to prove lazy connection, initialization/version negotiation, tool/resource/prompt discovery, brokered auth and rejected identity mismatch, schema rejection, deadlines, cancellation and cleanup. Serving stays off and unrelated servers never connect. Feed untrusted instructions through browser, MCP and a synthetic plugin result; assert no unauthorized transfer or privilege increase. Verify separate browser profiles, assisted login with synthetic credentials and denial of unapproved upload/elevation ([Round 4](../round-4-decisions.md) Q46–Q52, [Round 8](../round-8-decisions.md) Q123–Q126). |
| Full dry runs | Reproduce an isolated coding dry run with fixture-only file operations and an allowlisted test command, plus a smart-home dry run against simulated state only. Include permission-denied and timeout paths, verify exact actions and evidence, and assert no host, account or physical device effects ([project brief](../agent-harness-project-brief.md), [work plan](../work-plan.md) gate B). |
| Shared WP04/WP05 gate | Agree and exercise cycle rejection, required/optional failure semantics, parallel joins, delegation depth/concurrency/budget and isolated competing writes retained for conflict review. Identify runtime evidence separately from persistent orchestration proof; carry cross-package checks forward until the WP05 boundary is exercised ([work plan](../work-plan.md), [Round 5](../round-5-decisions.md) Q58/Q62–Q65). |

Before close-out, record the exact test commands and results per row and run the existing local gates plus remote CI for the proposed revision. Report accepted, blocked and carried-forward checks explicitly; neither read-only fixture evidence nor green CI alone closes WP04 or gate B.

## Budget

Proposed cap: up to 4 agent-hours for the first read-only slice and 16 agent-hours total, including implementation, fixtures and review. €0 external spend; no live calls. Stop for owner review before exceeding either cap or widening access. Record wall time and any available token usage separately from this estimate; report unavailable usage as unmeasured.

## Slice history

Accepted slice proposals and their results are recorded verbatim in the [WP04 slice evidence](evidence/WP04-runtime-tools-slices.md). New accepted slices add one line here and their detail there.


## Result

Per-slice results are in the [slice evidence](evidence/WP04-runtime-tools-slices.md#result):

- [First slice — local fixture evidence](evidence/WP04-runtime-tools-slices.md#first-slice--local-fixture-evidence)
- [Runtime-safety slice — local fixture evidence](evidence/WP04-runtime-tools-slices.md#runtime-safety-slice--local-fixture-evidence)
- [Process-worker slice — local fixture evidence](evidence/WP04-runtime-tools-slices.md#process-worker-slice--local-fixture-evidence)
- [MCP slice — local fixture evidence](evidence/WP04-runtime-tools-slices.md#mcp-slice--local-fixture-evidence)
- [Dry-run slice — local fixture evidence](evidence/WP04-runtime-tools-slices.md#dry-run-slice--local-fixture-evidence)
- [Handoff slice — local fixture evidence](evidence/WP04-runtime-tools-slices.md#handoff-slice--local-fixture-evidence)
- [Browser slice — local fixture evidence](evidence/WP04-runtime-tools-slices.md#browser-slice--local-fixture-evidence)
- [Worker-pool slice — local fixture evidence](evidence/WP04-runtime-tools-slices.md#worker-pool-slice--local-fixture-evidence)
- [Shell tool slice — local fixture evidence](evidence/WP04-runtime-tools-slices.md#shell-tool-slice--local-fixture-evidence)
