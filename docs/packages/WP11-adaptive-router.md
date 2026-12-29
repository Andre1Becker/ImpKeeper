# WP11 — Adaptive router

- Status: planned — brief drafted 2026-12-22; no slice started. Open remainder: rule-based baseline, empirical scoring, benchmarks after WP03/WP06/WP07/WP10, Round 24 per-task model recommendation (Q291–Q295).
- Dependencies: WP03 capability registry, model consent, normalized errors and provider routes; WP06 route modes, policy scopes, quota/budget limits, exclusion reasons and selection/explanation record ([ADR 0045](../adr/0045-wp06-failover-integration.md), [ADR 0046](../adr/0046-wp06-route-policy-scopes.md)); WP07 context budget, compression and rotation records; WP10 event/trace contracts and Model Performance Registry with evidence classes and calibration ([ADR 0086](../adr/0086-adaptive-intelligence-boundary.md)); WP05 task execution, checkpoints and session handover; WP12/WP13 composer display of the recommendation (Round 24 Q294). The first slice is fixture-backed and needs no live accounts, providers, paid calls or remote deployment.
- Reviewer: owner for scope and budget; independent review of ranking determinism, evidence handling and the pin/privacy/budget/consent invariants before empirical-scoring slices are accepted.

## Package files

- [Objective, scope and budget](details/WP11-scope.md)
- [Acceptance tests](details/WP11-checks.md)
## Result

Not started; brief drafted only. No code, test or contract change exists yet.
