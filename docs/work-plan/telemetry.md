# Telemetry measurement requirements

Part of the [ImpKeeper work plan](../work-plan.md).

Follow [Round 10 Q190](../round-10-decisions.md). These are planned measurements, not collected results. The fixture-backed [telemetry contract](../contracts/telemetry-contracts.md) version 3, the accepted [minimal task trace and usage report slice](../packages/evidence/WP10-telemetry-analytics-slices.md#accepted-slice--minimal-task-trace-and-usage-report-fixture-backed) (ADR 0135) and the accepted [telemetry report, export and retention CLI slice](../packages/evidence/WP10-telemetry-analytics-slices.md#accepted-slice--telemetry-report-export-and-retention-cli-fixture-backed) (ADR 0136) record the record shapes, correlation ids, labels, cost and redaction rules, the derived minimal task trace and usage report and the `usage-report`/`telemetry-prune` CLI surface over recorded fixtures, and the accepted [configurable telemetry retention policy and deletion audit rows slice](../packages/evidence/WP10-telemetry-analytics-slices.md#accepted-slice--configurable-telemetry-retention-policy-and-deletion-audit-rows-fixture-backed) (telemetry contract 3, ADR 0137) records the per-project retention policy record, the `retention-policy` CLI and the deletion and policy audit rows. Instrumentation across WP03–09 and collection beyond fixtures are incomplete.

- Record input, output, reasoning, cache-read, cache-write and uncached tokens, cache hits, hit rate, time to first token, stream and total latency, output tokens/s and reasoning tokens/s where separable.
- Record runtime for every task, attempt, phase, tool call, subagent, workflow step, compression, retrieval and classification call, plus waiting time by reason and queue time.
- Record requested versus effective effort and note whether a reasoning summary exists. Never store hidden chain-of-thought content.
- Label every value as measured/provider-reported, calculated or estimated. Keep cost pricing snapshots and distinguish actual from estimated spend.
- Keep metrics project-scoped, redacted and exportable, with configurable retention and deletion. Default collection excludes prompt and raw-output bodies.
