# SynapBench implementation roadmap

Current-only program view for agents. Detailed slice history, test counts and CI run IDs moved to the [roadmap history archive](archive/roadmap-history.md); the completed discovery plan and earlier work-plan status narrative are in the [work plan history archive](archive/work-plan-history.md). Current scope, acceptance checks and gates are in the [work plan](work-plan.md), decisions in the [round records](round-1-decisions.md) and per-slice evidence in the [package briefs](packages/README.md).

Last reviewed: 2026-12-20. All ten interview rounds are decided; the standing owner approval covers slice proposals, implementation starts and owner reviews. Every accepted slice is fixture-only evidence — no live accounts, credentials, paid calls, remote deployment or schedules. Live-evidence prerequisites (mixed currency-neutral ceilings, authorized routes, second device, review path, manual checks) are recorded in [Round 20](round-20-decisions.md); no live test has been executed.

## Package status

| Package | State | Latest accepted slice | Open remainder |
|---|---|---|---|
| [WP00 Discovery](packages/WP00-discovery.md) | Complete (accepted 2026-12-16) | Decision review and ADRs 0010–0013 | — |
| [WP01 Foundation](packages/WP01-foundation.md) | Complete (accepted 2026-12-16) | Build, migration and replay in CI | — |
| [WP02 Security and vault](packages/WP02-security-vault.md) | Complete (accepted 2026-12-16) | Policy, vault, broker, remote boundary, sandbox, audit | Independent security review (Gate E); WP16 passkey amendment not started |
| [WP03 Provider adapters](packages/WP03-provider-adapters.md) | Complete (accepted 2026-12-16) | Six adapters, capability registry, model consent (fixtures) | Authorized live smoke runs; non-streaming parsing and mid-stream abort; [route-aware, currency-neutral live-call policy and live-smoke harness](packages/WP03-provider-adapters.md#accepted-slice--route-aware-currency-neutral-live-call-policy-and-live-smoke-harness-fixture-backed) (accepted 2026-12-20 under the standing owner approval, remote CI run 50618322461 on `0f054ac`); [live HTTPS transport, explicit live-smoke command and runbook](packages/WP03-provider-adapters.md#accepted-slice--live-https-transport-explicit-live-smoke-command-and-runbook-fixture-tested) (accepted 2026-12-20 under the standing owner approval, remote CI run 50626134578 on `870ac18`) |
| [WP04 Runtime and tools](packages/WP04-runtime-tools.md) | Complete, fixture-scoped (accepted 2026-12-17) | Read-only fixture, MCP, dry-run, handoff, browser, worker pool, shell tool slices | Real toolchain execution beyond fixtures; WP05 persistence/orchestration integration; live smoke evidence |
| [WP05 Orchestrator](packages/WP05-orchestrator.md) | In progress — handover integration accepted | WP06/WP07 handover integration (ADR 0070, contract 35, schema 30) | Historical ETA after WP10 (Q252); Goal ETA aggregation (Q253); Android/product-API surfaces; activity-office inspector; owner decision on waiting-time accounting; package closure and Gate C |
| [WP06 Quota and failover](packages/WP06-quota-failover.md) | In progress — all five scope items delivered | Quota and cost telemetry boundary (ADR 0048, contract 5, schema 17) | Live provider quota/billing/reset smoke tests; real billing payloads; separately authorized paid fallback; WP15 review; closure and Gate C |
| [WP07 Context engine](packages/WP07-context-engine.md) | In progress — five slices accepted | Five-configuration benchmark and CI gates (ADR 0053, contract 5, schema 20) | Live provider/embedding/compression/ranking evidence; WP15 review; closure and Gate C |
| [WP08 Knowledge and memory](packages/WP08-knowledge-memory.md) | In progress — five slices accepted | Telemetry boundary, semantic-backend status and fuzz gates (ADR 0058, contract 5, schema 25) | Live embedding/ranking evidence; WP09 extension integration; WP15 review; closure and Gate D |
| [WP09 Extension manager](packages/WP09-extension-manager.md) | In progress — all five scope items delivered | Compatibility adapters, provenance, registry staging and telemetry boundary (ADR 0069, extension contract 5, orchestrator contract 34, schema 30) | Real third-party execution, real Git fetching/registry downloads, real SDKs, WP02 verification of approval references; Hermes migration Q135 to WP15; WP15 review; closure and Gate D |
| [WP10 Telemetry and analytics](agent-harness-project-brief.md) | Not started (no brief) | Telemetry data-contract boundaries only, in WP06–WP09 slices | Package brief, event/trace instrumentation across WP03–09, analytics/UI |
| [WP11 Adaptive router](agent-harness-project-brief.md) | Not started (no brief) | — | Package brief; rule baseline, empirical scoring, benchmarks after WP03/WP06/WP07/WP10 |
| [WP12 Interface concepts and shell](packages/WP12-interface.md) | In progress — full scenario end states accepted | Full scenario end states (interface contract 13, ADR 0078) | WP13 integration and product API; manual assistive-technology/OS-keyboard/native-zoom checks; packaged installers; WP12 closure and Gate D |
| [WP13 Live UI and dashboards](packages/WP13-live-ui-dashboards.md) | In progress — first slice accepted 2026-12-20 under the standing owner approval | Versioned product API contract and durable task/event stream binding (product API contract 1, ADR 0081, remote CI run 50631331091 on `f05b92d`) | Live streaming/replay UI, approvals, steering, task controls, management views and dashboards budgeted separately |
| [WP14 Self-optimization](agent-harness-project-brief.md) | Not started (no brief) | — | Package brief; proposals, regression detection, rollback; Suggest default |
| [WP15 Integration and release](agent-harness-project-brief.md) | Not started (no brief) | — | Package brief; end-to-end scenarios, independent security/architecture review, packaging, upgrade/restore, Hermes migration Q135 |
| [WP16 Mobile companion](packages/WP16-mobile-companion.md) | Proposed — not implemented | — | Brief proposed (Rounds 13–16, ADR 0038/0039); needs WP02 passkey amendment and versioned product API/event-stream contract |
| [WP17 Activity office and achievements](packages/WP17-activity-office-achievements.md) | In progress — four slices accepted (first slice 2026-12-19; Workbench Office view accepted 2026-12-20, CI 50583782551 on `0adef82`; Office controls and worker inspector accepted 2026-12-20, CI 50589024855 on `e000d85`; App-wide achievements page and unlock notices accepted 2026-12-20, CI 50599273171 on `ea1853b`) | App-wide achievements page and unlock notices (interface contract 11, ADR 0076) | Live integration and Android parity budgeted separately |

WP05, WP06, WP07, WP08 and WP12 each already have accepted slices listed in their briefs; WP12 also depends on WP10 (historical ETA) and WP13 (live binding).

## Phases

| Phase | Packages | Exit |
|---|---|---|
| Discovery | WP00 | Sourced provider/license matrix, threat model, ADRs, storage/recovery/isolation/provider/UI prototypes; stack confirmed. Blocks WP01. |
| Foundation | WP01, WP10 event schema, WP12 mockups | Build, migration and replay reproducible in CI. Three UI concepts presented for owner choice. |
| Security and runtime | WP02, WP03, WP04 | Policy engine, vault, remote auth, isolated tools; provider adapters; agent loop and MCP. |
| Orchestration | WP05, WP06, WP07 | Persistent tasks, recovery, failover, context engine and rotation. Shared handover contract agreed before parallel WP07 work. |
| MVP demonstration | WP02–WP10, WP12, WP13 slices | Two authorized generative routes; remote second-device recovery scenario in the work plan passes with real evidence. |
| Product completion | WP08–WP11, WP13, WP16, WP17 | Isolated knowledge, extensions, full telemetry, adaptive routing, complete interface, Android mobile companion, activity office and app-wide achievements. |
| Optimization | WP14 | Proposals, regression tests, rollback; Suggest default, no automatic structural changes. |
| Release | WP15 | Packaging, upgrade/restore, security and architecture review, documentation. |

## Gates

| Gate | Scope | Status | Exit requirement |
|---|---|---|---|
| A | WP00–01, WP12 design after WP00; WP10 schema starts with WP01 | WP00–01 accepted; WP12 Workbench shell selected and built | Approve discovery findings; reproduce build, migration and replay in CI |
| B | WP02–04 | Package work complete under the approved fixture-only scope; live evidence outstanding | Vault/sandbox/restore tests, six adapter contracts, authorized live smoke tests, coding and smart-home dry runs; MVP demonstration passes with real evidence |
| C | WP05–07 (WP06 and WP07 after shared contracts) | Open | Full package closures of WP05–07 |
| D | WP08–11 (WP09 after WP08; WP13 incremental as APIs stabilize) | Open | Full package closures of WP08–11, including WP12/WP13 live integration |
| E | WP14–15 | Open | Independent security and architecture review; release packaging, upgrade/restore and documentation |

A partial dependency permits integration only against a reviewed contract, never full package sign-off. The standing owner approval closes no package, gate or live-evidence gate.

## MVP demonstration

The remote second-device recovery scenario in the [work plan](work-plan.md#mvp-acceptance-scenario--recover-a-coding-task-remotely) is not executed. [Round 20](round-20-decisions.md) (2026-12-20) records the authorized live routes (OpenAI subscription and Anthropic subscription under ADR 0009 experimental harness-emulation OAuth; DeepSeek API key additionally available), the mixed live-test ceilings (API-key routes 10 billing-currency units total, 2 per run, abort at 80 %, currency-neutral per Q269; subscription/OAuth plan quota only, max one run/day), the same-LAN TLS second device and the review/manual-check paths; the live smoke harness, the live smoke runs and the scenario itself remain unexecuted. Offline fixtures alone pass only the control flow, never the MVP gate.

## Open work (ordered)

1. **WP09 closure:** all five scope items are delivered and accepted (the fifth slice is recorded in the [WP09 brief](packages/WP09-extension-manager.md)); closure review and carried-forward items (live evidence, Hermes migration Q135, WP15 review) remain.
2. **WP05 handover slice:** [WP06/WP07 handover integration](packages/WP05-orchestrator.md#accepted-slice--wp06wp07-handover-integration) — failover adoption of the canonical-context handover and cross-package handover evidence; accepted 2026-12-19 under the standing owner approval with local fixture/gate evidence (orchestrator contract 35, quota/failover contract 6, context-engine contract 6, schema 30 unchanged) and passing remote CI run [50514813100](https://github.com/Andre1Becker/SynapBench/actions/runs/50514813100) on `29f9d6d`; WP05 closure remains proposed and Gate C remains open.
3. **WP12/WP13 integration:** live binding, product API, manual accessibility/OS-keyboard/native-zoom checks, packaged installers; the [WP12 full scenario end states slice](packages/WP12-interface.md#accepted-slice--full-scenario-end-states-fixture-backed) was accepted 2026-12-20 under the standing owner approval with remote CI run 50611054990 on `fa60465` passed; the [WP12 shared-element morphing between views slice](packages/WP12-interface.md#accepted-slice--shared-element-morphing-between-views-fixture-backed) was accepted 2026-12-20 under the standing owner approval with remote CI run 50605329870 on `59ddcc2` passed. The [WP13 — Live UI and dashboards](packages/WP13-live-ui-dashboards.md) brief and its first slice (versioned product API contract and durable task/event stream binding) are accepted 2026-12-20 under the standing owner approval with local fixture/gate evidence and passing remote CI run 50631331091 on `f05b92d` recorded in the brief; later slices remain proposed and unauthorized.
4. **WP10, WP11, WP14:** telemetry/analytics across WP03–09, adaptive router after WP03/06/07/10, self-optimization after WP08–11.
5. **Live evidence (Gate B/MVP):** prerequisites recorded 2026-12-20 in [Round 20](round-20-decisions.md): mixed currency-neutral ceilings, OpenAI/Anthropic subscription routes under ADR 0009 and a DeepSeek API key, same-LAN TLS second device, fresh independent agent review now with an external human reviewer before Gate E, and owner manual checks on the Linux desktop with Linux-first packaging; route-aware, currency-neutral/multi-currency ceiling handling is required before live runs; the [WP03 live-call policy and live-smoke harness slice](packages/WP03-provider-adapters.md#accepted-slice--route-aware-currency-neutral-live-call-policy-and-live-smoke-harness-fixture-backed) is accepted 2026-12-20 under the standing owner approval (local fixture/gate evidence and remote CI run 50618322461 on `0f054ac`; the policy and harness are fixture-backed with no live transport yet); the [WP03 live HTTPS transport, explicit live-smoke command and runbook slice](packages/WP03-provider-adapters.md#accepted-slice--live-https-transport-explicit-live-smoke-command-and-runbook-fixture-tested) is accepted 2026-12-20 under the standing owner approval (local fixture/gate evidence and remote CI run 50626134578 on `870ac18`; the transport and explicit command are fixture-tested and no live smoke run has been executed yet). Outstanding: run live provider smoke tests with the owner runbook and the MVP demonstration, and execute the reviews and manual checks.
6. **WP16/WP17:** WP17 first slice (contract and fixture-backed projection slice) is accepted 2026-12-19 under the standing owner approval with local fixture/gate evidence and remote CI run 50546381698 on `647c137` passed; the second WP17 slice ([Workbench Office view (fixture-backed)](packages/WP17-activity-office-achievements.md#accepted-slice--workbench-office-view-fixture-backed)) is accepted 2026-12-20 under the standing owner approval with local fixture/build and gate evidence and passing remote CI run 50583782551 on `0adef82`; the third WP17 slice ([Office controls and worker inspector (fixture-backed)](packages/WP17-activity-office-achievements.md#accepted-slice--office-controls-and-worker-inspector-fixture-backed)) is accepted 2026-12-20 under the standing owner approval with local fixture/build and gate evidence and passing remote CI run 50589024855 on `e000d85`; the fourth WP17 slice ([App-wide achievements page and unlock notices (fixture-backed)](packages/WP17-activity-office-achievements.md#accepted-slice--app-wide-achievements-page-and-unlock-notices-fixture-backed)) is accepted 2026-12-20 under the standing owner approval with local fixture/build and gate evidence and passing remote CI run 50599273171 on `ea1853b`; later WP17 slices remain proposed. WP16 stays proposed and needs the WP02 passkey amendment and product API contract first.
7. **WP15:** end-to-end scenarios, independent security/architecture reviews, packaging, upgrade/restore, Hermes migration Q135.

## Highest risks

- Provider authentication, subscription terms and quota behavior are unverified and vary by account; discovery must cite sources and separate experimental routes.
- Cryptography, sandboxing and remote access need independent review before stable.
- Task recovery across uncertain external effects cannot promise exactly-once behavior; reconciliation and owner decisions are required.
- Context optimization savings and routing gains are hypotheses until measured against baselines; no savings are claimed yet.
- Compatibility with Hermes, Claude Code, Codex and other ecosystems is a target, not tested support.

## Maintenance for agents

- Keep this file current-only. When a slice is accepted (implemented and CI-recorded), update only its package row, affected gate row and Open work. Record slice evidence, test counts and CI run IDs in the package brief, not here; append dated historical narrative to the [roadmap history archive](archive/roadmap-history.md) when needed.
- Source of truth: scope and decisions = [round records](round-1-decisions.md) + `docs/adr/`; acceptance checks = [work plan](work-plan.md); per-slice evidence = [package briefs](packages/README.md).
- Under the standing owner approval, do not write "awaiting owner review" for CI-recorded slices; package closures, Gate exits and live-evidence gates stay evidence-gated.
