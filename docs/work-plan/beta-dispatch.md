# 2. Protect dispatch and prove recovery

[Beta status](beta-release-ready.md) · [Rules](beta-rules.md)

After the chat and setup path, resolve [security](security.md), [provider](provider.md) and [recovery](orchestration-recovery.md) dependencies before closing C. Pull B1 forward if a chat or setup route needs disclosure enforcement. Exit with a tested refusal path for every effect and comparable recovery traces.

| ID | Packages (lead first) | Needs | Deliverable and exit test |
|---|---|---|---|
| B1 | [WP02](../packages/WP02-security-vault.md) [WP03](../packages/WP03-provider-adapters.md) | Q278 | Classify inputs, default unknown to confidential and intersect disclosure profiles on primary, fallback and resume. Pause on mismatch; keep secrets out of model input. [Accepted with fixture evidence](../packages/evidence/WP02/records-03.md); real provider terms open. |
| B2 | [WP02](../packages/WP02-security-vault.md) [WP05](../packages/WP05-orchestrator.md) | B1 | Bind stop to the actual grant store. Revoke during dispatch and restart; prove no new effect until authorized release. |
| B3 | [WP04](../packages/WP04-runtime-tools.md) [WP05](../packages/WP05-orchestrator.md) | B2 S4 | Apply steering invalidation and impact budgets beyond the report loop. Exercise isolated real toolchain and MCP paths, CPU/RAM refusal and stale leases. |
| B4 | [WP02](../packages/WP02-security-vault.md) [WP13](../packages/WP13-live-ui-dashboards.md) | S7 | Rotate TLS certificates, document trust installation and test existing/revoked sessions. Preserve durable pairing without re-authentication per Round 32. |
| B5 V | [WP02](../packages/WP02-security-vault.md) [WP04](../packages/WP04-runtime-tools.md) [WP13](../packages/WP13-live-ui-dashboards.md) | B3 B4 | Check phone revocation, two-machine worker identity only, stop and sandbox restore. Reconcile Gate B adapter contracts, smoke and coding/smart-home dry runs; no worker execution implied. |
| C1 | [WP05](../packages/WP05-orchestrator.md) [WP04](../packages/WP04-runtime-tools.md) | B3 | Wire Q275 reversible writes to a production caller. Prove preview, fenced apply, undo and conflict refusal; exercise checkpoint fork through serve without replaying effects. |
| C2 | [WP05](../packages/WP05-orchestrator.md) [WP10](../packages/WP10-telemetry-analytics.md) | C1 | Record Goal, attempt and slot ETA history. Separate active work from waits and suppress unsupported estimates across restart. |
| C3 V | [WP05](../packages/WP05-orchestrator.md) [WP06](../packages/WP06-quota-failover.md) | B3 | Reconcile post-MVP finding 2 against target quota wait, wake and restart. Keep unreproduced cases explicit. Verify scheduler, delegation, controls and drift/stagnation stops. |
| C4 | [WP03](../packages/WP03-provider-adapters.md) [WP06](../packages/WP06-quota-failover.md) | B1 | Expose the opt-in plan quota probe and classify unsupported, unknown and stale readings without treating them as zero. |
| C5 V | [WP06](../packages/WP06-quota-failover.md) [WP03](../packages/WP03-provider-adapters.md) | C3 C4 | Compare real quota, reset and billing payloads with reservations and denial traces. Require separate paid authorization or exclude that route; no live claim from injection. |
| C6 | [WP07](../packages/WP07-context-engine.md) [WP04](../packages/WP04-runtime-tools.md) [WP10](../packages/WP10-telemetry-analytics.md) | B1 B3 | Wire compression compatibility into runner and telemetry. Fall back safely for incompatible models; preserve protected context on rotation and handover. |
| C7 V | [WP07](../packages/WP07-context-engine.md) [WP08](../packages/WP08-knowledge-memory.md) | C6 | Run the five context configurations, compare retrieval, embeddings, ranking and compression on matched tasks. Check rotation, quality, tokens, cost and duration with live labels. |
| C8 V | [WP15](../packages/WP15-integration-release.md) [WP05](../packages/WP05-orchestrator.md) [WP06](../packages/WP06-quota-failover.md) [WP07](../packages/WP07-context-engine.md) | B5 C2 C5 C7 | Review B and C evidence per package, including Q275/Q278, emergency stop and unresolved risks. Return defects to owners; block C on any missing closure. |
