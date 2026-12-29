# WP07 — Context engine

- Status: In progress — seven slices accepted. Open remainder: Live provider/embedding/compression/ranking evidence; automatic Q312 report production (explicit host call only), runner semantic-compression requests, manual rotation and live evidence for compression-compatibility signals (Round 26; accepted with fixture evidence in [records-02](evidence/WP07/records-02.md)); WP15 review; closure and Gate C. The full status history and per-slice evidence are in the [slice evidence](evidence/WP07/evidence-01.md#status-history).
- Dependencies: WP01 event envelope, redacted artifact/event storage and migrations; WP03 capability registry context/output limits, usage labels and pricing provenance ([provider contracts](../contracts/provider-contracts.md)); WP05 task state, checkpoints, recovery, emergency stop and session/provider handover contract v1 (canonical provider-neutral context snapshots and reference-only replacement attempts); WP06 failover and route switching; WP04 tool-result sources and fixtures. The first slice is fixture-backed and needs no live models, providers, credentials or paid calls.
- Reviewer: owner for scope and budget; independent review of protected-context preservation, redaction/artifact retention, rotation policy and benchmark methodology before slice acceptance.

## Package files

- [Objective, scope and budget](details/WP07-scope.md)
- [Acceptance tests](details/WP07-checks.md)
- [Slice history; Result](evidence/WP07/records-01.md)
- [Compression compatibility wiring in runner and telemetry (beta C6)](evidence/WP07/records-02.md)
- [Evidence by topic](evidence/WP07-context-engine-slices.md)
