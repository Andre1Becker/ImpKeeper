# Acceptance tests

[WP10-telemetry-analytics](../WP10-telemetry-analytics.md)

## Acceptance tests

Every row is exercised on recorded fixtures with an injected clock unless labelled build or live; fixture, build and live evidence stay separate, and nothing here is a result yet.

| Criterion | Observable check |
|---|---|
| Complete task trace (project brief, [work plan](../../work-plan/telemetry.md)) | One fixture task emits a linked trace across request, tool, phase, attempt, task, subagent and workflow levels with stable correlation IDs; every required measurement from Q190 is present and labelled; no hidden chain-of-thought content or raw prompt/output body is stored by default. |
| Accurate aggregation and labels (project brief, Q190) | Aggregates over fixture events match hand-computed totals; measured/provider-reported, calculated, estimated and unknown values never collapse into one another; cost carries currency and pricing snapshot version; estimate-versus-outcome calibration is computed and reported per workload class (Q282) without uncalibrated confidence acting as a gate. |
| Model Performance Registry (Q271, Q97, Q101) | Registry records are project-scoped with samples, successes, partial results, failures and uncertainty; evidence classes stay distinct; version and configuration context is recorded; WP11 reads the registry through the agreed contract; no component both selects and persists changes (ADR 0086). |
| Redaction, retention and isolation ([work plan](../../work-plan/adaptive-routing.md), Q115) | Canary secrets never appear in storage, events, reports or exports; retention expiry and owner deletion remove the records; cross-project aggregation stays off unless explicitly enabled; exported fields carry no other project's data. |
| Export and dashboards boundary (Q156) | Export produces the documented fields and format; querying the report creates no model request; UI view rendering is deferred to WP13. |
| Contracts and evidence | `docs/contracts/telemetry-contracts.md`, ADR(s), brief result, migration upgrade tests and docs-link checks are updated; every claimed check names the executed command or manual review; default CI makes no live provider call. |
