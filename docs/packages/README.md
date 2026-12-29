# Work package briefs

Per-package briefs with scope, acceptance tests and the current slice. Create `WPxx-<slug>.md` here when a package starts and keep it updated at completion. Accepted slice proposals and per-slice results live in [`evidence/`](evidence/) (see the brief size rule below). Current package state and open work are tracked in the [roadmap](../roadmap.md); removed index narrative is in the [package index history archive](../archive/packages-index-history.md); acceptance checks are in the [work plan](../work-plan.md).

| Brief | State |
|---|---|
| [WP00 — Discovery](WP00-discovery.md) | Complete |
| [WP01 — Foundation](WP01-foundation.md) | Complete; Round 25 non-interactive and terminal `impkeeper setup` accepted with fixture evidence (review fixes not re-reviewed) the `doctor.setup` check and the `project new`/`profile new` terminal wizards likewise; activation enforcement (slice 6) accepted with fixture evidence; interactive start of the first-run wizard (slice 7) accepted with fixture evidence; core setup step audit, resume and activation evidence (slice 11, beta S1) accepted with fixture evidence; privacy and budget setup sections with safe skip defaults (slice 12, beta S2) accepted with fixture evidence; remote-root refusal, indexing filters and the recorded empty extension default (slice 13, beta S3) accepted with fixture evidence; effective autonomy and audited persistent overrides (slice 14, beta S4) accepted with fixture evidence, no production effect yet; guarded setup writes over the product API (slice 15, beta S5) accepted with fixture evidence; remaining doctor coverage (slice 16, beta S7) accepted with fixture evidence, [CI run 52450048850](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52450048850) |
| [WP02 — Security and vault](WP02-security-vault.md) | Complete |
| [WP03 — Provider adapters](WP03-provider-adapters.md) | Complete (fixture scope; live smoke runs recorded) |
| [WP04 — Runtime and tools](WP04-runtime-tools.md) | Complete (fixture scope) |
| [WP05 — Orchestrator](WP05-orchestrator.md) | In progress |
| [WP06 — Quota and failover](WP06-quota-failover.md) | In progress — all five scope items delivered |
| [WP07 — Context engine](WP07-context-engine.md) | In progress |
| [WP08 — Knowledge and memory](WP08-knowledge-memory.md) | In progress |
| [WP09 — Extension manager](WP09-extension-manager.md) | In progress — all five scope items delivered |
| [WP10 — Telemetry and analytics](WP10-telemetry-analytics.md) | In progress |
| [WP11 — Adaptive router](WP11-adaptive-router.md) | Planned — brief drafted |
| [WP12 — Interface concepts and shared shell](WP12-interface.md) | In progress |
| [WP13 — Live UI and dashboards](WP13-live-ui-dashboards.md) | In progress — first-run setup views (beta S6) accepted with fixture evidence |
| [WP14 — Self-optimization](WP14-self-optimization.md) | Planned — brief drafted |
| [WP15 — Integration and release](WP15-integration-release.md) | In progress |
| [WP16 — Mobile companion](WP16-mobile-companion.md) | Proposed — not implemented |
| [WP17 — Activity office and achievements](WP17-activity-office-achievements.md) | In progress — four fixture slices accepted |
| [WP18 — Conversations (chat)](WP18-conversations.md) | In progress — slice 1 implemented; slice 2 accepted with fixture evidence; slice 3 accepted with fixture evidence; slice 4a accepted with fixture evidence; slice 4b accepted with fixture evidence (tasks in chat done, model-initiated tools open; slice 5a task proposals accepted with fixture evidence, slice 5b (proposals in the chat window) accepted with fixture evidence, slice 5c (confirmed task results in chat) accepted with fixture evidence, H2 (one bound read requested by a reply) accepted with fixture evidence, H3 (approval, denial and confirmed result in the chat history) accepted with fixture evidence) |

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
