# WP11 — Adaptive router

- Status: in progress — first slice (beta D9 deterministic rule-based route ranking, adaptive routing contract 1) proposed 2026-12-30; implementation pending. Open remainder: empirical scoring (D10), escalation and effort reduction (D10), per-task recommendation (D11), frozen-baseline benchmarks (D8 open), Round 24 Q291–Q295.
- Dependencies: WP03 capability registry, model consent, normalized errors and provider routes; WP06 route modes, policy scopes, quota/budget limits, exclusion reasons and selection/explanation record ([ADR 0045](../adr/0045-wp06-failover-integration.md), [ADR 0046](../adr/0046-wp06-route-policy-scopes.md)); WP07 context budget, compression and rotation records; WP10 event/trace contracts and Model Performance Registry with evidence classes and calibration ([ADR 0086](../adr/0086-adaptive-intelligence-boundary.md)); WP05 task execution, checkpoints and session handover; WP12/WP13 composer display of the recommendation (Round 24 Q294). The first slice is fixture-backed and needs no live accounts, providers, paid calls or remote deployment.
- Reviewer: owner for scope and budget; independent review of ranking determinism, evidence handling and the pin/privacy/budget/consent invariants before empirical-scoring slices are accepted.

## Package files

- [Objective, scope and budget](details/WP11-scope.md)
- [Acceptance tests](details/WP11-checks.md)
- [Slice proposal — D9 deterministic rule-based route ranking](evidence/WP11/records-01.md)
## Result

First slice proposed ([D9 rule ranking](evidence/WP11/records-01.md), adaptive routing contract 1); implementation pending. Empirical scoring, escalation and effort reduction, per-task recommendation, frozen-baseline benchmarks, live evidence, WP11 closure and Gate D stay open.
