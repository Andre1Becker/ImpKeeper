# Work package briefs

Per-package briefs with scope, acceptance tests and per-slice evidence. Create `WPxx-<slug>.md` here when a package starts and keep it updated at completion. Current package state and open work are tracked in the [roadmap](../roadmap.md); removed index narrative is in the [package index history archive](../archive/packages-index-history.md); acceptance checks are in the [work plan](../work-plan.md).

| Brief | State |
|---|---|
| [WP00 — Discovery](WP00-discovery.md) | Complete |
| [WP01 — Foundation](WP01-foundation.md) | Complete |
| [WP02 — Security and vault](WP02-security-vault.md) | Complete |
| [WP03 — Provider adapters](WP03-provider-adapters.md) | Complete (fixture scope; live smoke runs recorded) |
| [WP04 — Runtime and tools](WP04-runtime-tools.md) | Complete (fixture scope) |
| [WP05 — Orchestrator](WP05-orchestrator.md) | In progress |
| [WP06 — Quota and failover](WP06-quota-failover.md) | In progress |
| [WP07 — Context engine](WP07-context-engine.md) | In progress |
| [WP08 — Knowledge and memory](WP08-knowledge-memory.md) | In progress |
| [WP09 — Extension manager](WP09-extension-manager.md) | In progress |
| [WP12 — Interface concepts and shared shell](WP12-interface.md) | In progress |
| [WP13 — Live UI and dashboards](WP13-live-ui-dashboards.md) | In progress |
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

## Result
Changes, tests actually run, measurements, unresolved risks and next steps. Separate fixtures from live evidence and estimates from measurements.
```
