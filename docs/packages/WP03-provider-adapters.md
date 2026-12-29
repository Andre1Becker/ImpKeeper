# WP03 — Provider adapters, capability registry and model consent

- Status: Complete (fixture scope; live smoke runs recorded). Open remainder: live evidence for changed routes; live plan-quota probe run (Round 29; probe and classification accepted with fixture evidence in [records-02](evidence/WP03/records-02.md), no CLI/host command caller and no live probe run carried forward); sourced provider terms for data classes (Q278; [beta B1](evidence/WP02/records-03.md) accepted with fixture evidence). Status history and per-slice evidence are in the [slice evidence](evidence/WP03/evidence-01.md#status-history).
- Dependencies: WP00 (complete, accepted 2026-12-16; [provider matrix](../discovery/1a-provider-matrix.md), [2b prototype](../discovery/2-prototype-results.md)); WP01 (complete, accepted 2026-12-16; [foundation contracts](../contracts/foundation-contracts.md)); WP02 (complete, accepted 2026-12-16; [security contracts](../contracts/security-contracts.md) — vault, broker, audit and policy primitives)
- Reviewer: owner (Andre1Becker) for gate B; independent review of the provider/auth boundary and credential handling remains a WP15 gate (Round 3, ADR 0009)

## Package files

- [Objective, scope and budget](details/WP03-scope.md)
- [Acceptance tests](details/WP03-checks.md)
- [Slice history; Result](evidence/WP03/records-01.md)
- [Opt-in plan quota probe and reading classification (beta C4)](evidence/WP03/records-02.md)
- [Evidence by topic](evidence/WP03-provider-adapters-slices.md)
- Beta B1 (provider disclosure profiles, checked before every call) is recorded in the [WP02 records](evidence/WP02/records-03.md).
