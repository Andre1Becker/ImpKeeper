# WP10 — Telemetry and analytics

- Status: In progress. Open remainder: remaining event/trace instrumentation (beta D4 recorded partial — headline request-to-effect trace stays at event/count level); [registry](evidence/WP10/records-04.md) refinements (Q97 classes, tool/agent context, Q282 estimates, WP11 consumption); analytics beyond the first project-window read model (per-model or per-provider token, cost and event attribution; elapsed/waiting seconds and remaining metrics; remaining [U5](../work-plan/beta-workbench.md) panels and UI export beyond analytics and task ETA); background/automatic retention scheduling, project-wide non-event sweeps. Status history and per-slice evidence are in the [slice evidence](evidence/WP10/evidence-01.md#status-history).
- Dependencies: WP01 event envelope, event types, signed replay cursor, storage migrations and fixture layout; boundary telemetry already delivered by WP05, WP06 ([ADR 0048](../adr/0048-wp06-telemetry-boundary.md)), WP07 ([ADR 0052](../adr/0052-wp07-cache-inspector.md)), WP08 ([ADR 0058](../adr/0058-wp08-telemetry-boundary.md)) and WP09 ([ADR 0069](../adr/0069-wp09-provenance-registry-telemetry.md)); integration points in WP03, WP04, WP05, WP06, WP07, WP08 and WP09. Consumed by WP11 (Model Performance Registry, Round 22 Q271), WP12/WP13 (analytics view, historical ETA), WP14 (optimization evidence), Round 18 ETA (Q250, Q256), Round 24 recommendation history (Q292) and Round 26 compression-compatibility signal (read-only). The first slice is fixture-backed and needs no live accounts, providers, paid calls or remote deployment.
- Reviewer: owner for scope and budget; independent data-integrity and privacy review before trace, export and retention slices are accepted.

## Package files

- [Objective, scope and budget](details/WP10-scope.md)
- [Acceptance tests](details/WP10-checks.md)
- [Slice proposal — project analytics read model; Slice history; Result; Explicit usage-report stdout canary](evidence/WP10/records-01.md)
- [provider-reported token usage evidence; out-of-order effective-clock telemetry; compression-compatibility signal count (cross-link)](evidence/WP10/records-02.md)
- [Result — D4 trace WP03–09 evidence, missing evidence and retry reconciliation (partial, fixture-backed)](evidence/WP10/records-03.md)
- [Model Performance Registry (beta D5, accepted with fixture evidence)](evidence/WP10/records-04.md)
- [Analytics dimensions and redacted export (beta D6, accepted with fixture evidence)](evidence/WP10/records-05.md)
- [Non-event retention and opt-in schedule (beta D7, accepted with fixture evidence)](evidence/WP10/records-06.md)
- [Evidence by topic](evidence/WP10-telemetry-analytics-slices.md)
