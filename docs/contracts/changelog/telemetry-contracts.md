# Telemetry contract changelog

Version history of the [telemetry contract](../telemetry-contracts.md). The contract document states only the current version; each slice that changes it adds one row here and updates the affected contract section. ADRs record the decisions and the [WP10 slice evidence](../../packages/evidence/WP10-telemetry-analytics-slices.md) records tests and CI runs.

| Version | Date | ADR | Change | Commit |
|---|---|---|---|---|
| 1 | 2026-12-24 | [0135](../../adr/0135-wp10-task-trace-usage.md) | Add the derived minimal task trace, labelled usage report and redacted export over the existing event ledger and boundary telemetry (`task_trace`, `task_usage_report`, `export_task_telemetry`) | pending |

Version 1 records `TELEMETRY_CONTRACT_VERSION = 1` with no SQLite schema, migration, event type, product API, interface or UI contract change: the strict fail-closed `TaskTrace`/`TaskTraceEntry`/`TraceCorrelation` shapes (five trace sources, fixed phases, bounded correlation ids, `telemetry_trace` validation), the `UsageReport` shape with per-value labels (elapsed and waiting time by reason, per-label token totals, cache observation totals and calculated weighted hit rate, requested versus effective effort, cost buckets keyed by currency, pricing snapshot version and label, task outcome, attempt/tool/step/effect/subagent counts and subagent aggregate and parallel time, `telemetry_report` validation), the single-line `TelemetryExport` format with fail-closed full-value redaction (`telemetry_export`, `telemetry_redaction`), the retention/deletion semantics of derived read models and the fixture scenario `trace-usage`. Proposed 2026-12-24 under the standing owner approval; the implementation commit fills this record.
