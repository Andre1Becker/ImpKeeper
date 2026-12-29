# 3. Knowledge, measurement and routing

[Beta status](beta-release-ready.md) · [Rules](beta-rules.md)

Use reviewed C contracts while external checks are pending. [Knowledge](context-knowledge.md) precedes [extensions](extensions-migration.md); [telemetry](telemetry.md) must cover WP03–09 before [routing](adaptive-routing.md) is benchmarked. Exit with isolated retrieval and explainable routing against an agreed baseline.

| ID | Packages (lead first) | Needs | Deliverable and exit test |
|---|---|---|---|
| D1 | [WP08](../packages/WP08-knowledge-memory.md) | C7 | Add experience provenance, verification and source invalidation. Unverified or stale experience never influences routing; deletion removes derived access. [Proposed](../packages/evidence/WP08/records-02.md#slice--experience-provenance-verification-and-source-invalidation-beta-d1). |
| D2 | [WP08](../packages/WP08-knowledge-memory.md) [WP09](../packages/WP09-extension-manager.md) | D1 | Integrate scoped retrieval with extension activation. Test quarantine, index rebuild, revoked grants and cross-project canaries before loading external content. |
| D3 | [WP09](../packages/WP09-extension-manager.md) [WP04](../packages/WP04-runtime-tools.md) | D2 | Exercise a pinned third-party extension in isolation. Verify install disabled, explicit grant, revoke, rollback and bounded MCP output. |
| D4 | [WP10](../packages/WP10-telemetry-analytics.md) | D3 C6 | Trace WP03–09 from request to effect and recovery. Flag missing evidence, reconcile retries and retain measured, estimated and unknown usage separately. |
| D5 | [WP10](../packages/WP10-telemetry-analytics.md) | D4 | Build workload-class performance records with sample sizes, outcome, cost, retries and confidence. Check sparse data and calibration against held-out outcomes. |
| D6 | [WP10](../packages/WP10-telemetry-analytics.md) [WP13](../packages/WP13-live-ui-dashboards.md) | D4 | Extend project windows to model/provider/task dimensions. Reconcile filters, comparisons and redacted exports against source rows with canaries. |
| D7 | [WP10](../packages/WP10-telemetry-analytics.md) | D4 | Apply retention and deletion to non-event tables and derivatives. Verify opt-in scheduling, bounded cleanup, interruption and disabled defaults. |
| D8 V | [WP11](../packages/WP11-adaptive-router.md) [WP14](../packages/WP14-self-optimization.md) | D5 | Freeze benchmark tasks, quality floors, regression tolerances and baseline measurements before tuning. Keep evaluation tasks separate from training examples. |
| D9 | [WP11](../packages/WP11-adaptive-router.md) | D8 C5 C7 | Rank eligible routes by deterministic rules. Show exclusion reasons and safe no-candidate handling; never override pins, consent, privacy or budgets. |
| D10 | [WP11](../packages/WP11-adaptive-router.md) | D9 D5 | Add empirical ranking, uncertainty, escalation and effort reduction. Compare with rules on matched successes, failures and cold starts; disable losing strategies. |
| D11 | [WP11](../packages/WP11-adaptive-router.md) [WP13](../packages/WP13-live-ui-dashboards.md) | D10 | Return a per-task advisory recommendation with rationale and effort. A manual selection wins and no request is sent by preview. |
