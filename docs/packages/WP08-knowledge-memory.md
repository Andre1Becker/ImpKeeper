# WP08 — Knowledge and memory

- Status: In progress — seven slices accepted. Open remainder: Live embedding/ranking evidence (C7); WP11 adaptive router consumer verifying experience influence (D9–D10); WP15 review; closure and Gate D. Round 22 Q281 `experience` records (beta D1) are accepted with fixture evidence in [records-02](evidence/WP08/records-02.md) and scoped retrieval with extension activation (beta D2) in [records-03](evidence/WP08/records-03.md). The full status history and per-slice evidence are in the [slice evidence](evidence/WP08/evidence-01.md#status-history).
- Dependencies: WP01 event envelope, redacted storage and registered SQLite migrations; WP02 project isolation, policy, grants, approvals and remote-access checks ([security contracts](../contracts/security-contracts.md)); WP03 consent, capability registry and provider limits ([provider contracts](../contracts/provider-contracts.md)); WP04 tool-result sources and fixtures; WP05 task state, checkpoints and session/provider handover; WP06 quota/failover and route policy; WP07 context engine retrieval hooks, redacted retained artifacts and profiles ([context-engine contracts](../contracts/context-engine-contracts.md)). The first slice is fixture-backed and needs no live models, providers, credentials, paid calls, embedding model or vector service.
- Reviewer: owner for scope and budget; independent review of cross-project isolation and scope-before-search, incremental invalidation and rebuild preservation, provenance/contradiction/preference rules, and deletion/redaction boundaries before slice acceptance.

## Package files

- [Objective, scope and budget](details/WP08-scope.md)
- [Acceptance tests](details/WP08-checks.md)
- [Slice history; Result](evidence/WP08/records-01.md)
- [Experience provenance, verification and source invalidation (beta D1)](evidence/WP08/records-02.md)
- [Scoped retrieval with extension activation (beta D2)](evidence/WP08/records-03.md)
- [Evidence by topic](evidence/WP08-knowledge-memory-slices.md)
