# SynapBench implementation roadmap

All ten interview rounds are decided; see the [work plan](work-plan.md) for acceptance checks and the individual [round records](round-1-decisions.md). This page is the consolidated program view. WP00 discovery is complete; WP01 foundation is complete (owner accepted 2026-12-16); WP02 is complete (owner accepted 2026-12-16; 86 tests and remote CI run 49887301812 passed on `ae81781`); WP03 is complete (owner accepted 2026-12-16; 115 tests, reproducible provider fixture and remote CI runs 49893055787/49893578241 passed); WP04 is complete (owner accepted 2026-12-17 on the approved fixture-only scope and budget; 232 tests and remote CI runs 50003147221/50003574437 passed). [WP05 — Orchestrator](packages/WP05-orchestrator.md) brief was created 2026-12-17 and is in progress (steering and authority-backed recovery accepted by the owner; delegation admission, durable root slots, explicit interrupted-slot reconciliation and task-level join blocking verified locally with combined CI run 50036125229; live WP02 dispatch authority accepted by the owner 2026-12-17 with CI runs 50039444495/50040611380/50041165682; the host-metered worker budget/deadline slice (ADR 0031, contract version 5) was accepted by the owner 2026-12-17 with local gate evidence, passing remote CI run 50044918558 on `06c8196` and CI-record run 50045427702 on `8e1e528`; host-side denial blocking verified locally with passing remote CI run 50051947429 on `781f736` (ADR 0032, contract v6), pending owner review; nested durable delegation slots verified locally with passing remote CI run 50056071852 on `4f45c06` (ADR 0033, contract v7, schema 7), pending owner review; durable verified receipts and checkpoint links verified locally (ADR 0034, contract v8, schema 8; 323 tests across 37 suites, 13 CLI fixtures), pending remote CI and owner review; competing-write handling, loop detection, triggers and emergency stop still open). Nothing here authorizes live accounts, spending or schedules.

## Phases

| Phase | Packages | Exit |
|---|---|---|
| Discovery | WP00 | Sourced provider/license matrix, threat model, ADRs, storage/recovery/isolation/provider/UI prototypes; stack confirmed. Blocks WP01. |
| Foundation | WP01, WP10 event schema, WP12 mockups | Build, migration and replay reproducible in CI. Three UI concepts presented for owner choice. |
| Security and runtime | WP02, WP03, WP04 | Policy engine, vault, remote auth, isolated tools; provider adapters; agent loop and MCP. |
| Orchestration | WP05, WP06, WP07 | Persistent tasks, recovery, failover, context engine and rotation. Shared handover contract agreed before parallel WP07 work. |
| MVP demonstration | WP02–WP10, WP12, WP13 slices | Two authorized generative routes; remote second-device recovery scenario in work-plan passes with real evidence. |
| Product completion | WP08–WP11, WP13 | Isolated knowledge, extensions, full telemetry, adaptive routing and complete interface. |
| Optimization | WP14 | Proposals, regression tests, rollback; Suggest default, no automatic structural changes. |
| Release | WP15 | Packaging, upgrade/restore, security and architecture review, documentation. |

## Gates

- **A:** WP00–01 plus WP12 design after WP00; WP10 schema starts with WP01.
- **B:** WP02–04.
- **C:** WP05–07; WP06 and WP07 after shared contracts.
- **D:** WP08–11, with WP09 after WP08 and WP13 incremental as APIs stabilize.
- **E:** WP14–15 with independent security and architecture review before release.

A partial dependency permits integration only against a reviewed contract, never full package sign-off.

## Highest risks

- Provider authentication, subscription terms and quota behavior are unverified and vary by account; discovery must cite sources and separate experimental routes.
- Cryptography, sandboxing and remote access need independent review before stable.
- Task recovery across uncertain external effects cannot promise exactly-once behavior; reconciliation and owner decisions are required.
- Context optimization savings and routing gains are hypotheses until measured against baselines; no savings are claimed yet.
- Compatibility with Hermes, Claude Code, Codex and other ecosystems is a target, not tested support.

## Immediate next step

The [WP05 durable verified receipt and checkpoint slice](packages/WP05-orchestrator.md#current-slice--durable-verified-receipts-and-checkpoint-links) under [ADR 0034](adr/0034-wp05-verified-delegation-evidence.md) has local fixture evidence (323 tests, 13 CLI fixtures); remote CI and owner review are pending, and prior slice reviews and Gate C remain open.

Parallel UI track: the owner [selected Workbench](packages/WP12-interface.md#owner-decision-2026-12-17) as the default. Agree on shell scope, budget and acceptance tests before implementation.

WP00 is complete: the owner accepted the [item 3 decision review](discovery/3-decision-review.md) on 2026-12-16, retaining the Round 2 direction with exceptions/trade-offs recorded in ADRs 0010–0013. WP01 is complete: the owner accepted the [WP01 brief](packages/WP01-foundation.md) and its results on 2026-12-16 (23 passing tests, green local gates, [remote CI run 49877647937](https://github.com/Andre1Becker/SynapBench/actions/runs/49877647937) for commit `c13ba37`). The [WP02 brief](packages/WP02-security-vault.md) (policy, vault, broker, remote boundary, sandbox, audit) is accepted (~10 agent-hours, €0, local fixtures only); is complete: the owner accepted its results on 2026-12-16 (86 passing tests, green local gates, remote CI run 49887301812 on `ae81781`). The [WP03 brief](packages/WP03-provider-adapters.md) (adapters, capability registry, model consent) is accepted (~12 agent-hours, €0, local fixtures only) and complete: the owner accepted its results on 2026-12-16 (115 passing tests, green local gates, reproducible provider fixture, remote CI runs 49893055787 on `1745836` and 49893578241 on `94feea4`). [WP04](packages/WP04-runtime-tools.md) is complete: the owner accepted its fixture-scoped results on 2026-12-17 (232 passing tests, green local gates, remote CI runs 50003147221 on `10c7e22` and 50003574437 on `12a5f31`). The first slice is the agent loop and one read-only report tool, and the process-worker slice records a sandboxed `synapbench-report-worker` child process with bounded stdout and kill deadlines locally, with passing remote CI run 49906610098 on `00c73fb`; the MCP client slice (recorded `2026-07-28` contract, lazy stdio/loopback HTTP fixtures, discovery, brokered auth, deadlines/cancellation, untrusted-content checks, serving disabled) has local gate evidence with 145 passing tests and passing remote CI run 49984928921 on `e377860`; the fixture-only coding and smart-home dry-run slice has local gate evidence with 153 passing tests and passing remote CI run 49987323074 on `22fe2b5`; the shared WP04/WP05 handoff slice has local gate evidence with 171 passing tests and passing remote CI run 49990733438 on `0ef2a2f`; the browser tool slice (per-project profile isolation, brokered assisted login, exact upload approval, host identity mismatch, elevation denial, untrusted content, sandboxed page reads) has local gate evidence with 189 passing tests and passing remote CI run 49994421535 on `9d7e3ce`; the worker-pool slice (shared bounded pool across concurrent workflows, live-ticket FIFO deadline/cancellation-aware queue, close semantics, RAII leases, budget requeue, multi-tool isolation) has local gate evidence with 210 passing tests and passing remote CI run 49999649462 on `9d310ab`. The shell tool slice (compiled allowlist, exact approval-scope binding, high-assurance checks, sandboxed shell worker with observed denial probes and sixteen fixture scenarios) has local gate evidence with 232 passing tests and passing remote CI run 50003147221 on `10c7e22`. Gate B package work is complete under the approved fixture-only scope; authorized live smoke evidence and the MVP demonstration remain outstanding, and real toolchain execution beyond fixtures and WP05 persistence/orchestration integration remain carry-forward items. WP05 is the next package. WP12 mockups remain a separate track. Nothing authorizes live accounts, spending or schedules. Before any live smoke test, record an explicit cost ceiling (all available accounts are permitted for later live tests).
