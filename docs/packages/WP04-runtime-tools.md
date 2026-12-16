# WP04 — Runtime and tools

- Status: in progress — owner approved the proposed scope and budget; starting the read-only slice
- Dependencies: WP01 [foundation contracts](../contracts/foundation-contracts.md), WP02 [security contracts](../contracts/security-contracts.md), WP03 [provider contracts](../contracts/provider-contracts.md) (all complete)
- Reviewer: owner for scope and close-out; independent review of the tool dispatch and data-flow boundary before close-out

## Objective and non-goals

Build the streaming agent loop and policy-mediated tool execution defined by the [project brief](../agent-harness-project-brief.md) and [work plan](../work-plan.md). In the first slice, a fixture provider requests one read-only tool for a saved test report. The runtime returns an evidence-backed answer citing the failing test and source line. A second project's report stays unread and out of model input, event history and exports. The full package adds MCP and isolated shell, browser and file operations, plus coding and smart-home dry runs.

This brief does not authorize live model calls, real accounts, production or physical device access, arbitrary host execution, remote deployment, spending or schedules. Provider selection/fallback and quota reservations belong to WP06; persistent tasks, scheduling, process restart, effect reconciliation and the full delegation lifecycle belong to WP05. The WP04 fixture is not the remotely recovered, two-live-provider MVP scenario. Extension installation/activation stays WP09 and product UI stays WP12/WP13. MCP serving remains disabled.

## Scope

- Proposed implementation paths: a `crates/synapbench-runtime/` crate; minimal wiring in `synapbench-core`, `synapbench-security`, `synapbench-providers`, `synapbench-cli` and `synapbench-fixture`; workspace manifest/lockfile and synthetic data under `fixtures/`. No storage migration unless separately scoped and reviewed. Do not weaken existing policies or change completed package result records.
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

## Result

### First slice — local fixture evidence

- Implemented the [read-only runtime contract](../contracts/runtime-contracts.md). The release CLI command `synapbench runtime-fixture` parses two offline SSE responses with the WP03 adapter, dispatches one policy-allowed read of a saved report and verifies the returned citation: `rejects_empty_name` at `src/validation.rs:27`.
- `synapbench runtime-fixture --scenario cross-project` returned `tool_denied`, no report read, no continuation and no project B canary in the captured requests or exported result. The event projection contains only fixed labels; this is not durable task history or a general filesystem sandbox.
- `cargo test --locked -p synapbench-cli --test runtime_fixture`: 7 passed. The CLI tests cover the citation and structured continuation, cross-project and explicit same-project WP02 denial, absent/mismatched evidence, malformed/incomplete/trailing events, oversized tool and report inputs, provider rate limit/quota/timeout and cooperative cancellation before start, during streaming and after the read. The refusal oracles check both raw output streams for distinct synthetic canaries. No retry or fallback is dispatched.
- Two independent reviews of the initial slice found a wire `tool_calls` vs normalized `tool_use` mismatch and gaps in policy, redaction and input-limit coverage. The offline WP03 adapter test reproduced the mismatch before the fix; the corrected run and the added negative cases pass.
- `cargo test --workspace --all-targets --locked`: 122 passed, 0 failed, 0 ignored. Format, strict Clippy, release build and the default live-call guard passed. Local `cargo deny check` passed with installed cargo-deny 0.20.2. [GitHub Actions run 49902512426](https://github.com/Andre1Becker/SynapBench/actions/runs/49902512426) passed on `4f3076b`: both `checks` (including pinned cargo-deny and Gitleaks) and `commit-policy` succeeded.
- €0 external spend; no live calls or real accounts. Agent-hours and tokens were not independently measured.
- WP04 remains in progress. This local evidence does not establish worker/tool deadlines, cancellation of a blocked worker, credential or approval revalidation, MCP, browser/shell/file operations, full dry runs, WP05 integration or remote CI.

### Runtime-safety slice — local fixture evidence

- Extended the [runtime contract](../contracts/runtime-contracts.md) and recorded [ADR 0016](../adr/0016-wp04-dispatch-safety-boundary.md). Dispatch now re-evaluates WP02 policy with trusted caller/target project and isolation flags, revalidates an optional approval binding against its exact scope hash at dispatch time, and resolves an optional credential reference only through a WP02 broker closure. Denials and waits export only fixed labels; credential canaries stay out of events, exports and provider input.
- One tool job runs in a named thread with a start signal and an absolute unix-second deadline from an injected fixed clock. `tool-timeout` and `cancel-during-dispatch` cancel and wake a blocked fixture worker through `ToolContext::wait_for_cancel`, wait for worker termination and discard bytes; no provider continuation follows. This is cooperative in-process cancellation, not process-isolated preemption.
- New CLI fixture scenarios: `malformed-response`, `tool-timeout`, `cancel-during-dispatch`, `approval-approved`, `approval-changed-target`, `revoked-grant`, `unrelated-credential`, `locked-vault-wait` and `missing-isolation`.
- `cargo test --locked -p synapbench-cli --test runtime_fixture`: 13 passed. The new cases assert malformed provider input never dispatches; timeout/cancellation stop a blocked worker with `worker_started=true`, `worker_stopped=true`, no read, one provider turn and no answer; an exact approved scope completes and is consumed while a changed target is `approval_invalid` with no read; revoked grants, unrelated credential references, locked-vault wait (one check, grant not consumed, no polling) and missing isolation fail closed without a read.
- `cargo test --workspace --all-targets --locked`: 128 passed, 0 failed, 0 ignored. Format, strict Clippy, release build, default live-call guard and local `cargo deny check` with cargo-deny 0.20.2 passed. [GitHub Actions run 49904863863](https://github.com/Andre1Becker/SynapBench/actions/runs/49904863863) passed on `535d146`: both `checks` (including pinned cargo-deny and Gitleaks) and `commit-policy` succeeded.
- €0 external spend; no live calls or real accounts. Agent-hours and tokens were not independently measured.
- Still open in WP04: process-isolated worker lifecycle/kill deadlines, MCP, browser, shell and file tools, full coding/smart-home dry runs and WP05 handoff integration. Local fixture evidence does not close WP04 or gate B.
