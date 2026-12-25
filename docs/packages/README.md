# Work package briefs

Per-package briefs with scope, acceptance tests and the current slice. Create `WPxx-<slug>.md` here when a package starts and keep it updated at completion. Accepted slice proposals and per-slice results live in [`evidence/`](evidence/) (see the brief size rule below). Current package state and open work are tracked in the [roadmap](../roadmap.md); removed index narrative is in the [package index history archive](../archive/packages-index-history.md); acceptance checks are in the [work plan](../work-plan.md).

| Brief | State |
|---|---|
| [WP00 — Discovery](WP00-discovery.md) | Complete |
| [WP01 — Foundation](WP01-foundation.md) | Complete |
| [WP02 — Security and vault](WP02-security-vault.md) | Complete (post-closure [operator vault and provider-consent seeding commands slice](evidence/WP02-security-vault-slices.md#accepted-slice--operator-vault-and-provider-consent-seeding-commands-fixture-backed) accepted 2026-12-24 under the standing owner approval; implementation CI run [51551701887](https://github.com/Andre1Becker/SynapBench/actions/runs/51551701887) on `2426112` passed; acceptance-commit CI run [51553802592](https://github.com/Andre1Becker/SynapBench/actions/runs/51553802592) on `5fdcbf5` passed (commit-policy, ui, desktop and checks jobs all succeeded)) |
| [WP03 — Provider adapters](WP03-provider-adapters.md) | Complete (fixture scope; live smoke runs recorded) |
| [WP04 — Runtime and tools](WP04-runtime-tools.md) | Complete (fixture scope) |
| [WP05 — Orchestrator](WP05-orchestrator.md) | In progress — [per-task impact budget accepted fixture-backed](evidence/WP05-orchestrator-slices.md#accepted-slice--per-task-impact-budget-fixture-backed) (orchestrator contract 40, schema 37, ADR 0151, accepted 2026-12-25 under the standing owner approval, implementation CI [51750345470](https://github.com/Andre1Becker/SynapBench/actions/runs/51750345470) on `b61ef8d` passed all four jobs (desktop, checks, ui, commit-policy); acceptance-commit CI [51754869776](https://github.com/Andre1Becker/SynapBench/actions/runs/51754869776) on `64f85dd` passed all four jobs (desktop, commit-policy, checks, ui)); [resource arbitration: fenced leases on named resources accepted fixture-backed](evidence/WP05-orchestrator-slices.md#accepted-slice--resource-arbitration-fenced-leases-on-named-resources-fixture-backed) (orchestrator contract 39, schema 36, ADR 0149, implementation CI [51695324125](https://github.com/Andre1Becker/SynapBench/actions/runs/51695324125) on `f533ce0` passed all four jobs (ui, checks, commit-policy, desktop); acceptance-commit CI [51704470272](https://github.com/Andre1Becker/SynapBench/actions/runs/51704470272) on `d31efa4` passed all four jobs (desktop, commit-policy, checks, ui); second Q277 sentence carried forward); [quota-wait primary-route retry accepted fixture-backed](evidence/WP05-orchestrator-slices.md#accepted-slice--quota-wait-primary-route-retry-fixture-backed) (runner contract 26, ADR 0146, accepted under the standing owner approval, implementation CI [51629219657](https://github.com/Andre1Becker/SynapBench/actions/runs/51629219657) on `7451fd9` passed all four jobs; owner live restart run open); [documented live quota injection at the adapter boundary accepted fixture-backed](evidence/WP05-orchestrator-slices.md#accepted-slice--documented-live-quota-injection-at-the-adapter-boundary-fixture-backed) (runner contract 25, ADR 0144, implementation CI [51607206700](https://github.com/Andre1Becker/SynapBench/actions/runs/51607206700) on `824a227`; acceptance-commit CI [51612118937](https://github.com/Andre1Becker/SynapBench/actions/runs/51612118937) on `10466ec` passed all four jobs (checks, commit-policy, ui, desktop); [owner live run passed](evidence/WP05-orchestrator-slices.md#live-evidence--injected-quota-denial-and-provider-b-handover-2026-12-24)); [lease-fenced continuation dispatch and wait mutation accepted fixture-backed](evidence/WP05-orchestrator-slices.md#accepted-slice--lease-fenced-continuation-dispatch-and-wait-mutation-fixture-backed) (runner contract 23, orchestrator contract 38, quota/failover contract 8, ADR 0141, implementation CI [51569116699](https://github.com/Andre1Becker/SynapBench/actions/runs/51569116699) on `4c4bf5e` and docs follow-up CI [51570049008](https://github.com/Andre1Becker/SynapBench/actions/runs/51570049008) on `777f537`; acceptance-commit CI [51571583625](https://github.com/Andre1Becker/SynapBench/actions/runs/51571583625) on `d32741d` passed) |
| [WP06 — Quota and failover](WP06-quota-failover.md) | In progress |
| [WP07 — Context engine](WP07-context-engine.md) | In progress |
| [WP08 — Knowledge and memory](WP08-knowledge-memory.md) | In progress |
| [WP09 — Extension manager](WP09-extension-manager.md) | In progress — [operator extension commands accepted](evidence/WP09-extension-manager-slices.md#accepted-slice--operator-extension-commands-and-local-management-on-the-real-service) (runner contract 27, ADR 0154, accepted 2026-12-25); [live extensions read route and minimal live extensions view accepted](evidence/WP13-live-ui-dashboards-slices.md#accepted-slice--extensions-read-route-and-minimal-live-extensions-view) (ADR 0155, accepted 2026-12-25) |
| [WP10 — Telemetry and analytics](WP10-telemetry-analytics.md) | In progress — [minimal task trace and usage report accepted](evidence/WP10-telemetry-analytics-slices.md#accepted-slice--minimal-task-trace-and-usage-report-fixture-backed) (fixture-backed, first slice; telemetry contract 1, ADR 0135; passing implementation CI run [51488020315](https://github.com/Andre1Becker/SynapBench/actions/runs/51488020315) on `8060410`; acceptance-commit CI run [51490778587](https://github.com/Andre1Becker/SynapBench/actions/runs/51490778587) on `d77c25d` passed (commit-policy, ui, desktop and checks jobs all succeeded)); [telemetry report, export and retention CLI accepted](evidence/WP10-telemetry-analytics-slices.md#accepted-slice--telemetry-report-export-and-retention-cli-fixture-backed) (fixture-backed, second slice; telemetry contract 2, ADR 0136; passing implementation CI run [51499393790](https://github.com/Andre1Becker/SynapBench/actions/runs/51499393790) on `a39177b`; acceptance-commit CI run [51502080576](https://github.com/Andre1Becker/SynapBench/actions/runs/51502080576) on `a9d143d` passed (commit-policy, ui, desktop and checks jobs all succeeded)); [configurable telemetry retention policy and deletion audit rows accepted](evidence/WP10-telemetry-analytics-slices.md#accepted-slice--configurable-telemetry-retention-policy-and-deletion-audit-rows-fixture-backed) (fixture-backed, third slice; telemetry contract 3, ADR 0137; passing implementation CI run [51529290194](https://github.com/Andre1Becker/SynapBench/actions/runs/51529290194) on `58416e4`; acceptance-commit CI run [51532136560](https://github.com/Andre1Becker/SynapBench/actions/runs/51532136560) on `deb6d69` passed (commit-policy, ui, desktop and checks jobs all succeeded)) |
| [WP11 — Adaptive router](WP11-adaptive-router.md) | Planned — brief drafted |
| [WP12 — Interface concepts and shared shell](WP12-interface.md) | In progress — [brand kit adoption (neon kit) accepted](evidence/WP12-interface-slices.md#accepted-slice--brand-kit-adoption-neon-kit) (ADR 0153); [optimization management view accepted fixture-backed](evidence/WP12-interface-slices.md#accepted-slice--optimization-management-view-fixture-backed) (interface contract 36, ADR 0150; implementation CI run [51697861207](https://github.com/Andre1Becker/SynapBench/actions/runs/51697861207) on `cf0c674` passed (commit-policy, desktop, ui and checks jobs all succeeded); acceptance-commit CI run [51702541073](https://github.com/Andre1Becker/SynapBench/actions/runs/51702541073) on `af17a06` passed (commit-policy, ui, desktop and checks jobs all succeeded)); [scheduler/trigger management view accepted fixture-backed](evidence/WP12-interface-slices.md#accepted-slice--scheduler-management-view-fixture-backed) (interface contract 35, ADR 0148; implementation CI run [51673919588](https://github.com/Andre1Becker/SynapBench/actions/runs/51673919588) on `f2c9ffb`; acceptance-commit CI run [51677942334](https://github.com/Andre1Becker/SynapBench/actions/runs/51677942334) on `d6ecd43` passed (commit-policy, ui, desktop and checks jobs all succeeded)); [analytics dashboard management view accepted fixture-backed](evidence/WP12-interface-slices.md#accepted-slice--analytics-management-view-fixture-backed) (interface contract 34, ADR 0147); [security dashboard management view accepted fixture-backed](evidence/WP12-interface-slices.md#accepted-slice--security-dashboard-management-view-fixture-backed) (interface contract 33, ADR 0145); [extension registry and provenance management view accepted fixture-backed](evidence/WP12-interface-slices.md#accepted-slice--extension-registry-and-provenance-management-view-fixture-backed) (interface contract 32, ADR 0138) |
| [WP13 — Live UI and dashboards](WP13-live-ui-dashboards.md) | In progress — [extensions read route and minimal live extensions view accepted](evidence/WP13-live-ui-dashboards-slices.md#accepted-slice--extensions-read-route-and-minimal-live-extensions-view) (product API contract 13, interface contract 37, ADR 0155, accepted 2026-12-25) |
| [WP14 — Self-optimization](WP14-self-optimization.md) | Planned — brief drafted |
| [WP15 — Integration and release](WP15-integration-release.md) | In progress — [reproducible MVP demo fixture and runbook accepted](evidence/WP15-integration-release-slices.md#accepted-slice--reproducible-mvp-demo-fixture-and-runbook-fixture-backed) (fixture-backed, first slice; passing implementation CI run [51513609967](https://github.com/Andre1Becker/SynapBench/actions/runs/51513609967) on `ecb5338`; acceptance-commit CI run recorded in the record commit) |
| [WP16 — Mobile companion](WP16-mobile-companion.md) | Proposed |
| [WP17 — Activity office and achievements](WP17-activity-office-achievements.md) | In progress |

## Template

```markdown
# WPxx — <title>

- Status: planned | in progress | blocked | complete
- Dependencies: WPxx, ...
- Reviewer: <name or role>

## Objective and non-goals
What this package must achieve and what it deliberately excludes.

## Scope
Allowed files, directories and tools. Public contracts that must be agreed before parallel work.

## Acceptance tests
Observable checks mapped to the work plan and the relevant decision rounds.

## Budget
Time, token or cost limits agreed before execution.

## Slice history
One link per accepted slice into `evidence/WPxx-<slug>-slices.md`.

## Result
One link per slice result into the evidence file.
```

### Brief size rule

Keep the brief to the current state: a one- or two-sentence status with the open remainder, objective, scope, acceptance tests, budget and the proposed or in-progress slice. When a slice is accepted, move its proposal section and its result block verbatim to [`evidence/WPxx-<slug>-slices.md`](evidence/) under unchanged headings (so anchors keep their slugs), add one line each to `## Slice history` and `## Result` in the brief, and point inbound links at the evidence file. Changes, tests actually run, measurements, unresolved risks and next steps stay recorded in the evidence file; separate fixtures from live evidence and estimates from measurements.

Prepared working briefs for slices that are not yet proposed live in [batch 2 slices 3–5 planned briefs](../planned-slices/batch-2-slices-3-5.md); they are not accepted proposals or commitments until their own proposal commits land.
