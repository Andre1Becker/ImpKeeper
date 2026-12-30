# WP11 — Adaptive router

- Status: In progress — first slice (beta D9 deterministic rule-based route ranking, adaptive routing contract 1) accepted with fixture evidence 2026-12-30. Open remainder: empirical ranking, uncertainty, escalation and effort reduction (D10), per-task recommendation (D11), System 1 assist, frozen-baseline benchmark, live evidence, WP11 closure and Gate D. Status history and per-slice evidence are in the [D9 evidence](evidence/WP11/records-01.md#result-accepted-with-fixture-evidence).
- Dependencies: WP03 capability registry, model consent, normalized errors and provider routes; WP06 route modes, policy scopes, quota/budget limits, exclusion reasons and selection/explanation record ([ADR 0045](../adr/0045-wp06-failover-integration.md), [ADR 0046](../adr/0046-wp06-route-policy-scopes.md)); WP07 context budget, compression and rotation records; WP10 event/trace contracts and Model Performance Registry with evidence classes and calibration ([ADR 0086](../adr/0086-adaptive-intelligence-boundary.md)); WP05 task execution, checkpoints and session handover; WP12/WP13 composer display of the recommendation (Round 24 Q294). The first slice is fixture-backed and needs no live accounts, providers, paid calls or remote deployment.
- Reviewer: owner for scope and budget; independent review of ranking determinism, evidence handling and the pin/privacy/budget/consent invariants before empirical-scoring slices are accepted.

## Package files

- [Objective, scope and budget](details/WP11-scope.md)
- [Acceptance tests](details/WP11-checks.md)
- [D9 deterministic rule-based route ranking (accepted with fixture evidence)](evidence/WP11/records-01.md)
## Result

First slice accepted with fixture evidence ([D9 rule ranking](evidence/WP11/records-01.md#result-accepted-with-fixture-evidence), adaptive routing contract 1, ADR 0207): eligible routes ranked by the deterministic rule baseline over the unchanged WP06 `evaluate_routes`, exclusion reasons in the fixed 17-label order, safe no-candidate handling and non-overridable pins, consent, privacy, disclosure, quota and budget. Open remainder: empirical ranking, uncertainty, escalation and effort reduction (D10), per-task recommendation and UI (D11/U6), System 1 assist, matched benchmark against a frozen baseline, live evidence, WP11 closure and Gate D.
