# ImpKeeper implementation roadmap

[Beta status and next action](work-plan/beta-release-ready.md) · [Package briefs](#package-status) · [Gate criteria](work-plan.md#delivery-sequence) · [Quality follow-up](work-plan/code-quality.md)

Current-only program view: package state and open work. Slice history, test counts and CI run IDs live in the [package briefs](packages/README.md) and their evidence files; removed text is in the [roadmap history archive](archive/roadmap-history.md). Scope, acceptance checks and gates are in the [work plan](work-plan.md), decisions in the [round records](round-1-decisions.md), open MVP items in the [MVP task list](mvp-task-list.md).

Accepted slices are fixture-backed unless a package records live evidence. Standing approval closes no package or gate.

## Package status

Open work is in the linked briefs. WP03 and WP04 completion covers fixture scope only.

| Package | State |
|---|---|
| [WP00 Discovery](packages/WP00-discovery.md) | Complete |
| [WP01 Foundation](packages/WP01-foundation.md) | Complete |
| [WP02 Security and vault](packages/WP02-security-vault.md) | Complete |
| [WP03 Provider adapters](packages/WP03-provider-adapters.md) | Complete |
| [WP04 Runtime and tools](packages/WP04-runtime-tools.md) | Complete |
| [WP05 Orchestrator](packages/WP05-orchestrator.md) | In progress |
| [WP06 Quota and failover](packages/WP06-quota-failover.md) | In progress |
| [WP07 Context engine](packages/WP07-context-engine.md) | In progress |
| [WP08 Knowledge and memory](packages/WP08-knowledge-memory.md) | In progress |
| [WP09 Extension manager](packages/WP09-extension-manager.md) | In progress |
| [WP10 Telemetry and analytics](packages/WP10-telemetry-analytics.md) | In progress |
| [WP11 Adaptive router](packages/WP11-adaptive-router.md) | In progress |
| [WP12 Interface](packages/WP12-interface.md) | In progress |
| [WP13 Live UI and dashboards](packages/WP13-live-ui-dashboards.md) | In progress |
| [WP14 Self-optimization](packages/WP14-self-optimization.md) | Planned |
| [WP15 Integration and release](packages/WP15-integration-release.md) | In progress |
| [WP16 Mobile companion](packages/WP16-mobile-companion.md) | Proposed |
| [WP17 Activity office and achievements](packages/WP17-activity-office-achievements.md) | In progress |
| [WP18 Conversations](packages/WP18-conversations.md) | In progress |

[Signature](packages/details/WP12-signature.md) is the selected default template and layout reference for WP12/WP13; implementation remains open. WP12 also depends on WP10 (historical ETA) and WP13 (live binding).

[Phases, decisions and risks](roadmap-details.md)

## Gates

[Gate status and exit requirements](roadmap-gates.md)

## MVP demonstration

[Accepted 2026-12-27 with stated limits](packages/evidence/WP15/evidence-04.md#mvp-demonstration-acceptance-2026-12-27). The scenario is the [remote second-device recovery](work-plan/mvp.md#mvp-acceptance-scenario--recover-a-coding-task-remotely); routes, live-test ceilings and review path are in [Round 20](round-20-decisions.md), provider B (Mistral API key) in [Round 30](round-30-decisions.md). Offline fixtures alone never pass the MVP gate.

## Open work (ordered)

[Beta status and next action](work-plan/beta-release-ready.md) links to the Linux candidate phases. Formal gate exits remain separate.

**Implementation priority:** [WP18 Conversations](packages/WP18-conversations.md) → [WP01 first-run wizard](packages/WP01-foundation.md) → remaining work below. This follows the [post-MVP decision](mvp-task-list.md#after-the-mvp-not-mvp-blocking). Finish the named scope, not every remainder in its package.

The list ranks remaining work, not mandatory start dates. Dependencies take precedence: for example, schedule required WP16/WP17 work before WP15 release sign-off. Apply the [slice selection and parallel work rules](work-plan.md#slice-selection-and-parallel-work) at each handoff.

1. **Gate C:** WP05, WP06 and WP07 remainders and closures.
2. **Gate D:** WP08–WP11 closures, including WP12/WP13 live integration.
3. **Gate E:** WP14 and WP15, including the independent reviews.
4. **WP16/WP17:** WP16 after the product API contract; WP17 live integration and Android parity.

## Maintenance for agents

- Keep this file current-only: package state and open work. When a slice is accepted, change only the affected package row, gate row or open item; record evidence, test counts and CI run IDs in the package brief, never here.
- Source of truth: decisions = [round records](round-1-decisions.md) and `docs/adr/`; acceptance checks = [work plan](work-plan.md); evidence = [package briefs](packages/README.md); MVP items = [MVP task list](mvp-task-list.md).
- Under the standing owner approval, do not write "awaiting owner review" for CI-recorded slices; package closures, Gate exits and live-evidence gates stay evidence-gated.
