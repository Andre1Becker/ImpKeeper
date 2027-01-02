# WP06 — Quota and failover

- Status: In progress — all five scope items delivered. Open remainder: Live quota, billing and reset tests with real payloads; separately authorized paid fallback; WP15 review; closure and Gate C. Status history and per-slice evidence are in the [slice evidence](evidence/WP06/evidence-01.md#status-history).
- Dependencies: WP03 provider contracts, capability registry, model consent, account routes and normalized errors/backoff ([provider contracts](../contracts/provider-contracts.md)); WP05 durable task state, wait reasons including `quota`/`budget`, checkpoints, recovery, emergency stop and session/provider handover contract v1 (`handover_task` kind `failover`); WP02 grants, approvals, credentials and project policy; WP01 event envelope and storage migrations. The first slice is fixture-backed and needs no live accounts, providers, credentials or paid calls.
- Reviewer: owner for scope and budget; independent review of atomic reservation/concurrency, reset/backoff clock semantics, and the failover authority/handover boundary before slice acceptance.

## Package files

- [Objective, scope and budget](details/WP06-scope.md)
- [Acceptance tests](details/WP06-checks.md)
- [Slice history; Result](evidence/WP06/records-01.md)
- [FT-03 successive provider limits, multi-handover and handover context (accepted partial, fixture evidence; runner contract 45, provider contract 9; implementation `50ac50e6`, CI run 53330203313)](evidence/WP06/records-03.md)
- [Plan-quota probe reading recording (beta C4, recorded in WP03)](evidence/WP03/records-02.md#slice--opt-in-plan-quota-probe-and-reading-classification-beta-c4)
- [Evidence by topic](evidence/WP06-quota-failover-slices.md)
