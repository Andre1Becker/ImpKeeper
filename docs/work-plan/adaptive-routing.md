# Adaptive routing and optimization acceptance checks

Part of the [SynapBench work plan](../work-plan.md).

Use [Round 7](../round-7-decisions.md) to separate runtime selection from changes to future behavior. These are planned tests. Suggest is the default; no experiment, paid call, background job or cross-project sharing is authorized by this plan.

- WP10/WP11: Compare rules, System 1 assistance and historical ranking on matched workloads. Inject sparse and stale observations, a provider outage and a correct policy denial. Verify attribution, uncertainty and hard exclusions before scoring. A strong score must not override a pin, unapproved model, privacy restriction or depleted budget.
- WP08/WP10/WP14: Use synthetic projects with identifying canaries. Test opt-out, one-sided consent, strict isolation, missing thresholds, small groups, permitted aggregates and deletion. Check exported fields and whether excluded projects influence routing. Never retrieve another project's records.
- WP09/WP14: Derive a project skill from successful fixtures and propose a local variant of an imported skill. Verify provenance, license, diff, original integrity and no activation without approval. Test instruction coverage after a proposed cleanup.
- WP11/WP14: Compare validated success, quality, time and total resources including retries and optimization overhead. Exhaust the optimizer budget and verify evaluation stops. Test a new workload outside the proposal's source examples and prohibit live side-effect replay.
- WP13/WP14: Demonstrate Suggest without writes to target configuration. Review, defer, reject and separately authorize a reversible change. Inject a regression and verify rollback preserves subsequent edits and revoked permissions. If revisions conflict, contain the affected behavior and request review. Check dashboard history against actual evidence.
