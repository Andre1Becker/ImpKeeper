# SynapBench implementation roadmap

All ten interview rounds are decided; see the [work plan](work-plan.md) for acceptance checks and the individual [round records](round-1-decisions.md). This page is the consolidated program view. WP00 discovery is complete (owner accepted the item 3 decision review on 2026-12-16); WP01 implementation and local/remote checks passed and WP02 has a brief awaiting owner acceptance. Nothing here authorizes live accounts, spending or schedules.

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

WP00 is complete: the owner accepted the [item 3 decision review](discovery/3-decision-review.md) on 2026-12-16, retaining the Round 2 direction with exceptions/trade-offs recorded in ADRs 0010–0013. The owner accepted the [WP01 brief](packages/WP01-foundation.md) on 2026-12-16. WP01 implementation now reproduces build, migration and event replay locally with 23 passing tests and green local gates (fmt, clippy, tests, release build, cargo-deny, gitleaks); [remote CI run 49877647937](https://github.com/Andre1Becker/SynapBench/actions/runs/49877647937) passed for commit `c13ba37`. WP01 remains **in progress** pending owner review before close-out. The [WP02 brief](packages/WP02-security-vault.md) (policy, vault, broker, remote boundary, sandbox, audit) was created 2026-12-16 and is planned pending owner acceptance of scope and budget; nothing authorizes live accounts, spending or schedules. Before any live smoke test, record an explicit cost ceiling (all available accounts are permitted for later live tests).
