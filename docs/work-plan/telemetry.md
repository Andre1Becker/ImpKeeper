# Telemetry measurement requirements

Part of the [SynapBench work plan](../work-plan.md).

Follow [Round 10 Q190](../round-10-decisions.md). These are planned measurements, not collected results. The fixture-backed [telemetry contract](../contracts/telemetry-contracts.md) version 2 and the accepted [minimal task trace and usage report slice](../packages/evidence/WP10-telemetry-analytics-slices.md#accepted-slice--minimal-task-trace-and-usage-report-fixture-backed) (ADR 0135, passing implementation CI run [51488020315](https://github.com/Andre1Becker/SynapBench/actions/runs/51488020315) on `8060410`; acceptance-commit CI run [51490778587](https://github.com/Andre1Becker/SynapBench/actions/runs/51490778587) on `d77c25d` passed (commit-policy, ui, desktop and checks jobs all succeeded)) record the record shapes, correlation ids, labels, cost and redaction rules and the derived minimal task trace and usage report over recorded fixtures; the current [telemetry report, export and retention CLI slice](../packages/WP10-telemetry-analytics.md#current-slice--telemetry-report-export-and-retention-cli-fixture-backed) (telemetry contract 2, ADR 0136) is proposed for the `usage-report`/`telemetry-prune` CLI surface. Instrumentation across WP03–09 and collection beyond fixtures are not implemented yet.

- Record input, output, reasoning, cache-read, cache-write and uncached tokens, cache hits, hit rate, time to first token, stream and total latency, output tokens/s and reasoning tokens/s where separable.
- Record runtime for every task, attempt, phase, tool call, subagent, workflow step, compression, retrieval and classification call, plus waiting time by reason and queue time.
- Record requested versus effective effort and note whether a reasoning summary exists. Never store hidden chain-of-thought content.
- Label every value as measured/provider-reported, calculated or estimated. Keep cost pricing snapshots and distinguish actual from estimated spend.
- Keep metrics project-scoped, redacted and exportable, with configurable retention and deletion. Default collection excludes prompt and raw-output bodies.
