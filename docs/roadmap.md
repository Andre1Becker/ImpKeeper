# SynapBench implementation roadmap

Current-only program view for agents: package state and open work only. Detailed slice history, test counts and CI run IDs are in the [roadmap history archive](archive/roadmap-history.md), the [work plan history archive](archive/work-plan-history.md), the [MVP task list history archive](archive/mvp-task-list-history.md) and the [package index history archive](archive/packages-index-history.md); per-slice evidence is in the [package briefs](packages/README.md). Current scope, acceptance checks and gates are in the [work plan](work-plan.md), decisions in the [round records](round-1-decisions.md) and open MVP items in the [MVP task list](mvp-task-list.md).

Last reviewed: 2026-12-22. All ten interview rounds are decided; the standing owner approval covers slice proposals, implementation starts and owner reviews. Accepted slices are fixture-backed except the owner-executed live smoke runs recorded in the [WP03 brief](packages/WP03-provider-adapters.md) (DeepSeek API key 2026-12-20; OpenAI Codex and Anthropic Claude Code subscriptions 2026-12-21, plan quota only). Live-evidence prerequisites (mixed currency-neutral ceilings, authorized routes, second LAN device, review path, manual checks) are recorded in [Round 20](round-20-decisions.md); the MVP demonstration, the reviews and the manual checks remain open.

## Package status

| Package | State | Open remainder |
|---|---|---|
| [WP00 Discovery](packages/WP00-discovery.md) | Complete | — |
| [WP01 Foundation](packages/WP01-foundation.md) | Complete | Round 23 installation doctor: remaining checks from owning packages carried forward; Round 25 first-run wizard/`synapbench setup` and `project new`/`profile new` wizards decided, not implemented (Q296–Q311; profile templates deferred, Q307) |
| [WP02 Security and vault](packages/WP02-security-vault.md) | Complete | Independent security review (Gate E); WP16 passkey amendment not started |
| [WP03 Provider adapters](packages/WP03-provider-adapters.md) | Complete (fixture scope; live smoke runs recorded) | DeepSeek model id and price snapshot need provider confirmation; refresh subscription smoke runs if needed; live evidence for any changed route |
| [WP04 Runtime and tools](packages/WP04-runtime-tools.md) | Complete (fixture scope) | Real toolchain execution beyond fixtures; WP05 persistence/orchestration integration; live smoke evidence |
| [WP05 Orchestrator](packages/WP05-orchestrator.md) | In progress | [Operator provider route file with vault/broker credentials in the headless CLI](packages/evidence/WP05-orchestrator-slices.md#accepted-slice--operator-provider-route-file-with-vaultbroker-credentials-in-the-headless-cli) (runner contract 15, ADR 0112, remote CI run [51147284158](https://github.com/Andre1Becker/SynapBench/actions/runs/51147284158) on `955657c`; fixture-backed); Round 22 P0 slices Q277 (resource arbitration), Q279 (impact budget), Q275 (checkpoint fork); ETA Q252 after WP10 and Q253 Goal aggregation; Android/product-API ETA surfaces; activity-office inspector; WP05 closure and Gate C |
| [WP06 Quota and failover](packages/WP06-quota-failover.md) | In progress — all five scope items delivered | Live provider quota/billing/reset smoke tests; real billing payloads; separately authorized paid fallback; WP15 review; closure and Gate C |
| [WP07 Context engine](packages/WP07-context-engine.md) | In progress — five slices accepted | Live provider/embedding/compression/ranking evidence; WP15 review; closure and Gate C |
| [WP08 Knowledge and memory](packages/WP08-knowledge-memory.md) | In progress — five slices accepted | Live embedding/ranking evidence; WP09 extension integration; WP15 review; closure and Gate D |
| [WP09 Extension manager](packages/WP09-extension-manager.md) | In progress — all five scope items delivered | Real third-party execution, real Git fetching/registry downloads, real SDKs; Hermes migration Q135 to WP15; WP15 review; closure and Gate D |
| [WP10 Telemetry and analytics](packages/WP10-telemetry-analytics.md) | Not started — brief drafted | MVP minimal trace and usage report; event/trace instrumentation across WP03–09; Model Performance Registry; analytics/UI |
| [WP11 Adaptive router](packages/WP11-adaptive-router.md) | Not started — brief drafted | Rule baseline, empirical scoring, benchmarks after WP03/WP06/WP07/WP10; Round 24 per-task model recommendation (Q291–Q295 decided 2026-12-21, not implemented) |
| [WP12 Interface concepts and shell](packages/WP12-interface.md) | In progress | Task controls, steering, approvals, pause, model/effort scope and emergency-stop UI; write-route wiring for `synapbench serve`; live browser evidence against a real write-capable service; required goal and composer goal wiring/free-text submission; full Workbench shell live binding over fixture scenarios/views and management surfaces; cursor retention across reload; second-device view; manual assistive-technology/OS-keyboard/native-zoom checks; packaged installers; Round 28 interface levels, contextual surfacing and habit adaptation (decided, not implemented); WP12 closure and Gate D |
| [WP13 Live UI and dashboards](packages/WP13-live-ui-dashboards.md) | In progress | Pause route with runner-supplied safe-point checkpoint; model/effort scope; emergency-stop read/report route; approval persistence across restart; live streaming/replay UI, management views and dashboards budgeted separately; WP13 closure and Gate D |
| [WP14 Self-optimization](packages/WP14-self-optimization.md) | Not started — brief drafted | Proposals, regression detection, rollback; Suggest default |
| [WP15 Integration and release](packages/WP15-integration-release.md) | Not started — brief drafted | End-to-end scenarios, independent security/architecture review, packaging, upgrade/restore, Hermes migration Q135 |
| [WP16 Mobile companion](packages/WP16-mobile-companion.md) | Proposed — not implemented | Brief proposed (Rounds 13–16, ADR 0038/0039); needs WP02 passkey amendment and versioned product API/event-stream contract |
| [WP17 Activity office and achievements](packages/WP17-activity-office-achievements.md) | In progress — four fixture slices accepted | Live integration and Android parity budgeted separately; later slices proposed |

WP12 also depends on WP10 (historical ETA) and WP13 (live binding).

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
| Later (post-1.0) | Round 22 P2 items: speculative execution opt-in (Q274), distributed workers with own ADR (Q273), hardware awareness beyond CPU/RAM admission, local model benchmarking, offline mode, portable project bundles, natural-language configuration | No 1.0 gate; enter only after release |

## Gates

| Gate | Scope | Status | Exit requirement |
|---|---|---|---|
| A | WP00–01, WP12 design after WP00; WP10 schema starts with WP01 | WP00–01 accepted; WP12 Workbench shell selected and built | Approve discovery findings; reproduce build, migration and replay in CI |
| B | WP02–04 | Fixture scope complete and live smoke evidence recorded; MVP demonstration not run | Vault/sandbox/restore tests, six adapter contracts, authorized live smoke tests, coding and smart-home dry runs; MVP demonstration passes with real evidence |
| C | WP05–07 (WP06 and WP07 after shared contracts) | Open | Full package closures of WP05–07, including the remaining Round 22 P0 WP05 slices (resource arbitration Q277, impact budget Q279, checkpoint fork Q275) |
| D | WP08–11 (WP09 after WP08; WP13 incremental as APIs stabilize) | Open | Full package closures of WP08–11, including WP12/WP13 live integration |
| E | WP14–15 | Open | Independent security and architecture review; release packaging, upgrade/restore and documentation, including WP15 disaster recovery and degraded modes (Round 22 Q280, Q284) |

A partial dependency permits integration only against a reviewed contract, never full package sign-off. The standing owner approval closes no package, gate or live-evidence gate.

## MVP demonstration

Not executed. The remote second-device recovery scenario is in the [work plan](work-plan.md#mvp-acceptance-scenario--recover-a-coding-task-remotely); the open MVP items are ordered in the [MVP task list](mvp-task-list.md). [Round 20](round-20-decisions.md) records the authorized live routes, the mixed live-test ceilings (API-key routes 10 billing-currency units total, 2 per run, abort at 80 %, currency-neutral per Q269; subscription/OAuth plan quota only, max one run/day), the same-LAN TLS second device and the review/manual-check paths. The authorized live smoke runs are executed and recorded in the [WP03 brief](packages/WP03-provider-adapters.md); the MVP scenario itself remains unexecuted. Offline fixtures alone pass only the control flow, never the MVP gate.

## Open work (ordered)

1. **WP09 closure (Gate D):** real third-party execution, real Git fetching/registry downloads and real SDKs; independent WP15 review; Hermes migration (Q135) stays assigned to WP15.
2. **WP05 closure (Gate C):** [operator provider route file with vault/broker credentials in the headless CLI](packages/evidence/WP05-orchestrator-slices.md#accepted-slice--operator-provider-route-file-with-vaultbroker-credentials-in-the-headless-cli) accepted 2026-12-22 (runner contract 15, ADR 0112, remote CI run [51147284158](https://github.com/Andre1Becker/SynapBench/actions/runs/51147284158) on `955657c`); Round 22 P0 slices Q277 (resource arbitration), Q279 (impact budget) and Q275 (checkpoint fork); ETA Q252 after WP10 and Q253 Goal aggregation; Android/product-API ETA surfaces; activity-office inspector; WP05 closure and Gate C.
3. **WP12/WP13 integration (Gate D):** remaining live binding (task controls, steering, approvals, pause, model/effort scope, emergency-stop UI, write-route wiring for `synapbench serve`, cursor retention across reload, second-device view), live browser evidence against a real write-capable service, manual accessibility/OS-keyboard/native-zoom checks, packaged installers, Round 28 interface levels/contextual surfacing/habit adaptation; WP12/WP13 closure.
4. **WP10, WP11, WP14:** telemetry/analytics across WP03–09 and the MVP trace/usage report, adaptive router after WP03/06/07/10, self-optimization after WP08–11.
5. **Live evidence (Gate B/MVP):** prerequisites recorded 2026-12-20 in [Round 20](round-20-decisions.md): mixed currency-neutral ceilings, authorized routes, same-LAN TLS second device, fresh independent agent review now with an external human reviewer before Gate E, and owner manual checks on the Linux desktop with Linux-first packaging. Open: DeepSeek model id and price snapshot confirmation, live route credentials and operator route files for runner and service, owner-executed live MVP scenario evidence and the second-device demonstration.
6. **WP16/WP17:** WP16 stays proposed and needs the WP02 passkey amendment and the product API contract first; WP17 open: live integration and Android parity, later slices proposed.
7. **WP15:** end-to-end scenarios, independent security/architecture reviews, packaging, upgrade/restore, Hermes migration Q135.
8. **Round 22 extension slices (decided 2026-12-21, not implemented):** P0 gaps not yet implemented as slices of WP02/WP03/WP05 required before the respective package closure (data classes and disclosure profiles Q278, impact budget Q279, resource and agent arbitration Q277, checkpoint fork Q275) and WP15 disaster recovery (Q280); drift/stagnation Q276 is accepted (fixture-backed); P1 in the WP08 (`experience` records Q281), WP10/WP11 (registry, estimation and calibration Q271/Q282) and WP14 briefs; P2 in the post-1.0 Later phase (Q273, Q274, Q283, Q284); see [Round 22](round-22-decisions.md), [ADR 0086](adr/0086-adaptive-intelligence-boundary.md) and [ADR 0087](adr/0087-data-classification-disclosure-profiles.md).
9. **Round 23 installation doctor (decided 2026-12-21; first slice accepted):** the command, doctor contract v1 and WP01 core checks (ADR 0098) are accepted fixture-backed in the [WP01 brief](packages/WP01-foundation.md); open: remaining checks from the owning packages carried forward and WP15 release/degraded-mode checks; see [Round 23](round-23-decisions.md).
10. **Round 25 first-run wizard (decided 2026-12-21, not implemented):** setup-record-driven first-run wizard and non-interactive `synapbench setup --manifest` for harness-driven installs, mandatory steps through the first project and first agent profile, per-step audited commits with activation gate, CLI first and UI later over the same step contract; WP01 owns the setup record, step/manifest contract and command, owning packages contribute steps; `project new`/`profile new` wizards over the same contract with Autonomous default, owner overrides confirmed once at change time and fixed runtime invariants (Q302–Q311); agent profile role templates deferred to a later slice (Q305, Q307); see [Round 25](round-25-decisions.md).
11. **Round 24 per-task model recommendation (decided 2026-12-21, not implemented):** one advisory recommended model plus effort in the task composer with reason and expandable alternates, derived from the WP11 ranking (Q98 rules, optional System 1 assist, WP10 registry history), with Q26 cold-start fallback, basis label and Q101 evidence class; never changes pins, routing modes, policy, budget or consent; System 1 assist enabled by default where consented, policy-permitted and within budget, with per-scope opt-out and rule fallback; WP11 owns the ranking (P1 brief after WP10 evidence), WP12/WP13 show it using the Q36 selection explanation; no new package; see [Round 24](round-24-decisions.md).
12. **Round 26 compression-compatibility detection (decided 2026-12-22, not implemented):** record a model report that compressed input or output could not be used as a compression-compatibility signal naming model and action, and apply no compression to that action for that model on later runs while protected-context, privacy and size rules apply (fit failure uses the Q76 rotate/change-model/restructure/ask path); WP07 owns the signal and skip trigger, WP10/WP13 display it read-only; owner amendment only, no implementation, scope or budget authorized; see [Round 26](round-26-decisions.md).
13. **Round 28 interface levels and contextual surfacing (decided 2026-12-22, not implemented):** **Interface level** bundles workspace preset, activity density, visual density/panel visibility and surfacing mode into Chat (new), Focus, Workbench (default), Control Center (maximum density) and Custom, presentation-only with safety invariants visible on every level; elements surface by real state in a non-reflowing edge zone with pin/mute and a "plop" spring appearance (fade under calm motion, none under reduced motion); the interface adapts to user habits (Q323) by suggest-and-confirm with opt-in apply-with-undo, presentation-only scope, local deterministic interaction counters (no content, model call or telemetry) and breakpoint-only, rate-limited, reversible changes (Q328–Q331); WP12 owns it, a rendered study and visual round precede any slice; see [Round 28](round-28-decisions.md).

## Highest risks

- Provider authentication, subscription terms and quota behavior are unverified and vary by account; discovery must cite sources and separate experimental routes.
- Cryptography, sandboxing and remote access need independent review before stable.
- Task recovery across uncertain external effects cannot promise exactly-once behavior; reconciliation and owner decisions are required.
- Context optimization savings and routing gains are hypotheses until measured against baselines; no savings are claimed yet.
- Compatibility with Hermes, Claude Code, Codex and other ecosystems is a target, not tested support.

## Maintenance for agents

- Keep this file current-only: package state and open work only. When a slice is accepted, update only its package row, affected gate row and Open work; record slice evidence, test counts and CI run IDs in the package brief, not here; append removed narrative to one of the history archives under `docs/archive/` when needed.
- Source of truth: scope and decisions = [round records](round-1-decisions.md) + `docs/adr/`; acceptance checks = [work plan](work-plan.md); per-slice evidence = [package briefs](packages/README.md); open MVP items = [MVP task list](mvp-task-list.md).
- Under the standing owner approval, do not write "awaiting owner review" for CI-recorded slices; package closures, Gate exits and live-evidence gates stay evidence-gated.
