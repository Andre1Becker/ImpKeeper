# Architecture extensions — gap analysis

Analysis of the [architecture extensions brief](architecture-extensions-brief.md) (owner, 2026-12-21) against the [project brief](agent-harness-project-brief.md), the round records, ADRs, package briefs and the [roadmap](roadmap.md). The owner accepted all Round 22 recommendations on 2026-12-21 ([Round 22](round-22-decisions.md), answer "alles empfehlung"); every placement and Round 22 reference below is now a decided requirement. Planned checks were appended to the [work-plan sections](work-plan.md#plan-sections) and to Round 22; none are results. State update 2026-12-22: the Round 22 Q276 drift/stagnation slice is accepted (fixture-backed); every other row stays decided or planned, not implemented.

**Status classes** (per brief "Planning Requirements"): *Decided* = requirement recorded in a round or ADR, no implementation; *Implemented (fixture)* = accepted slice with fixture/CI evidence only; *Live-validated* = live evidence recorded. No capability in this table is live-validated. *Gap* = no existing requirement; *Partial* = requirement exists but misses the named aspect.

## P0 — Reliability, safety and quality

| Capability | Existing coverage | Status | Gap | Proposed placement | Round 22 |
|---|---|---|---|---|---|
| Loop & stagnation detection | [Round 5](round-5-decisions.md) Q72 (repeated calls, oscillation, unproductive spending, strategy change after two identical failures); [ADR 0037](adr/0037-wp05-loop-detection.md) | Implemented (fixture) for repeated step outcomes | Stagnation by resource use without measurable progress (no progress metric defined) | WP05 slice | Q276 |
| Requirement drift detection | Q71 goals with success criteria/non-goals, Q73 evidence per criterion, Q64 intended write scope | Decided | No continuous check during execution; criteria checked only at completion | WP05 slice | Q276 |
| Resource arbitration | Q64 worktree isolation; [ADR 0036](adr/0036-wp05-competing-write-conflicts.md) competing writes; WP04 pool admission ([ADR 0022](adr/0022-wp04-worker-pool-boundary.md)) | Implemented (fixture) for file writes | Non-file resources (devices, hosts, browser profiles, accounts, external APIs) have no cross-task lease | WP05 slice | Q277 |
| Independent verification | Q65, Q102, [ADR 0034](adr/0034-wp05-verified-delegation-evidence.md); Gate E independent review | Decided; evidence retention implemented (fixture) | None beyond implementation | Existing WP05/WP15 | — |
| Data governance | Q34 project privacy policies (Local only … Custom), Q51 isolation, Q85 sensitivity per memory entry, Q52 untrusted sources | Decided; WP08 sensitivity implemented (fixture) | No data classification scheme for sources/artifacts; no provider-specific residency/retention/disclosure profile checked per call | WP02 + WP03 slices | Q278 |
| Execution safety | Q44 timed/one-time grants, Q54/Q74 emergency stop ([ADR 0041](adr/0041-wp05-emergency-stop.md)), leases/heartbeats ([ADR 0024](adr/0024-wp05-persistent-queue-and-lease-boundary.md)), deadlines ([ADR 0031](adr/0031-wp05-worker-budget-deadline-meter.md)), Q52 prompt injection | Implemented (fixture) | "Bounded impact": no per-task cap on the number/breadth of effects | WP02 policy + WP05 | Q279 |
| Disaster recovery | Q15 tested backups, Q182 encrypted backup before upgrade, WP02 backup/restore tests, Q186 docs | Decided; vault backup/restore implemented (fixture) | Whole-installation backup schedule, restore drill, defined degraded modes | WP15 (+WP02) | Q280 |

## P1 — Adaptive intelligence and efficiency

| Capability | Existing coverage | Status | Gap | Proposed placement | Round 22 |
|---|---|---|---|---|---|
| Model performance registry | Q97 workload profiles, Q101 evidence classes and uncertainty, Q103 failure attribution; [telemetry requirements](work-plan/telemetry.md) | Decided; telemetry boundaries only (WP06–WP09) | Name and owner of the registry not fixed; "cost per validated outcome" implied by Q96 | WP10 data product, read by WP11 | Q271 |
| Adaptive routing | Q35, Q98, Q99, Q26; WP11 | Decided; WP11 brief drafted 2026-12-22 | Context budget, skill and delegation-strategy selection not assigned to WP11 | WP11 (+WP07/WP05 inputs) | Q271 |
| Experience memory | Q85 memory layers, Q109 contradictions/stale facts, Q103 causes; WP08 lifecycle ([ADR 0056](adr/0056-wp08-memory-lifecycle.md)) | Partial | No record kind for verified solutions, failed approaches and root causes; no age/revision decay rule | WP08 slice | Q281 |
| Skill evolution | Q107, Q108, Q117; WP09 provenance | Decided; WP14 brief drafted 2026-12-22 | None | WP14 | — |
| Task estimation | Round 18 ETA ([ADR 0043](adr/0043-wp05-eta-values.md)); Q73 estimated vs actual cost; Q154 estimated cost in approvals | ETA implemented (fixture) | No pre-execution complexity/token/cost estimate as a recorded artifact | WP05 + WP10 | Q282 |
| Agent arbitration | Q65 reports are claims; ADR 0036 explicit candidate promotion | Partial | Evidence-based comparison of conflicting non-write results (answers, diagnoses) | WP05 | Q277 |
| Execution recovery | Q66 checkpoints, Q67 journal, Q111 no effect replay, event replay (WP01/WP12) | Partial | Checkpoint branching / task forking; reversible-operation registry | WP05 slice | Q275 |
| Confidence calibration | Q101 uncertainty intervals, empirical thresholds | Partial | Predicted-vs-verified comparison of confidence/estimates | WP10/WP11 | Q282 |

## P2 — Advanced capabilities and UX

| Capability | Existing coverage | Status | Gap | Proposed placement | Round 22 |
|---|---|---|---|---|---|
| Speculative execution | Q62 delegation limits, Q64 worktrees | Gap | Not specified | WP05/WP11 | Q274 |
| Distributed workers | [ADR 0001](adr/0001-independent-runtime.md) single runtime; project brief "avoid microservices until a need is demonstrated" | Gap (conflicts with current single-host direction) | Not specified | Post-1.0 or new package + ADR | Q273 |
| Hardware awareness | Q62 lower limits for hardware, Q175 hardware profiles, WP04 pool | Partial | CPU/RAM/GPU/VRAM admission in scheduling | WP04/WP05 | Q284 |
| Local model benchmarking | Q22 Ollama, Q26 validated local inference, Q100 benchmark before preferring | Decided (no Ollama adapter evidence) | Representative local workload set | WP03 + WP11 | Q284 |
| Offline operation | Q34 Local only policy, Q259 local embeddings, WP09 offline cache, Q214 mobile read-only cache | Partial | Whole-runtime offline mode definition | WP15 | Q284 |
| Portable projects | Conversation export (Q139), WP08 redacted export ([ADR 0057](adr/0057-wp08-retention-boundary.md)), Q135 Hermes import | Partial | Project bundle export/import incl. configuration and execution state | WP15 | Q284 |
| Decision inbox | Q154 central approval inbox, Q155 notification center | Decided (UI in WP13) | Clarifications, fallback and optimization decisions not in one prioritized queue | WP13 | Q283 |
| Execution transparency | Q36 route explanations, Q92 context inspector, WP04 dry runs, WP12 timeline ([ADR 0063](adr/0063-wp12-shared-task-views.md)) | Partial | Task-level plan dry run / outcome preview | WP05 + WP13 | Q283 |
| Natural language configuration | Q164 setup wizard only | Gap | Not specified | WP13/WP14 | Q283 |

## Cross-cutting — Adaptive Intelligence Engine

Round 7 Q95 already separates runtime selection, learning from verified outcomes and structural optimization, with a dedicated analyzer that only proposes; [ADR 0006](adr/0006-optimization-authority.md) records that separation and Q105/Q112/Q113 cover versioning, Suggest default, rollback and budgets. The brief's "primary objective" matches Q96. A single centralized component that both selects and persists optimizations would supersede ADR 0006 — see Q271. Priorities and gate placement: Q272.

## Planned acceptance checks

The planned checks for the decided Round 22 rows are appended to [security](work-plan/security.md), [orchestration and recovery](work-plan/orchestration-recovery.md), [adaptive routing](work-plan/adaptive-routing.md), [interface](work-plan/interface.md) and [development and release](work-plan/development-release.md), and summarised in [Round 22](round-22-decisions.md). They are planned, not results. Distributed workers (Q273), speculative execution (Q274 opt-in) and most P2 items (Q284) are deferred to the post-1.0 Later phase.
