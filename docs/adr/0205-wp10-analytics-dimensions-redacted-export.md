# ADR 0205 — WP10 analytics dimension attribution and redacted export

- Status: accepted with fixture evidence 2026-12-30 under the standing owner approval for beta D6 (WP10 + WP13 data side); telemetry contract 8; implemented in `ea92c8f`, implementation CI run 52727345978 green on all four jobs; independent review approved with all findings applied; fixture-backed, no live evidence
- Decision scope: WP10 beta D6; telemetry contract 7 to 8. No migration (schema 50 unchanged), no event type, no writer change, no UI, analytics view contract or product API change.
- Related: [telemetry contracts](../contracts/telemetry-contracts.md#project-analytics-read-model-v4), [analytics view contracts](../contracts/analytics-view-contracts.md), [WP10 brief](../packages/WP10-telemetry-analytics.md), [beta routing](../work-plan/beta-routing.md), [ADR 0187](0187-wp10-project-analytics-read-model.md), [ADR 0204](0204-wp10-model-performance-registry.md)

## Context

Beta D6 asks WP10 to extend project analytics windows to model, provider and task dimensions and to reconcile filters, comparisons and redacted exports against source rows with canaries. The version 7 project analytics read model ([ADR 0187](0187-wp10-project-analytics-read-model.md)) supports only the `task_status` filter, leaves the `models` and `providers` categories empty and has no export or canary guard.

The retained ledger attributes model and provider only on the route rows: `route_selection_explanations` and `failover_decisions` carry `selected_provider` and `selected_model` with a sequence and timestamp. `cost_evidence_recorded` keeps its strict 16-key payload without a provider or model; `context_cache_observations`, `step_outcomes` and `tasks` carry no model or provider column; `task_attempts.settings_json` is free-form user settings; `context_compression_signals.model` belongs to project-scoped active signals rather than a windowed route selection. Per-model token or cost attribution therefore cannot be derived without inventing a link.

## Decision

- Attribute a task to a provider and model at a point in time from its latest route row with `recorded_at ≤ t` across `route_selection_explanations` and `failover_decisions`, ties broken by source rank (`failover_decisions` outranks `route_selection_explanations`, so a failover wins an equal timestamp), then the highest `seq` (the same latest-route rule the D5 registry uses). Read and validate every retained route row of the project fail-closed (positive `seq`, non-negative `recorded_at`, identity-token provider/model when present) before any aggregation; a malformed row fails `telemetry_payload` with no partial model.
- Extend the read-model filter vocabulary (dimension order `provider`, `model`, `agent`, `tool`, `extension`, `task_status`, `task`) to support `provider`, `model` and `task`; `provider`/`model` match the attribution at `window.end_at`, `task` matches the task id, and `task_status` keeps its latest-transition rule. Values of the new dimensions are identity tokens; unsupported `agent`, `tool` and `extension` dimensions and malformed values stay refused with `telemetry_analytics_filter`. Several rows remain alternatives, and the same task set selected at the primary window end is used for the comparison window.
- Populate the `models` and `providers` breakdowns with the `calculated` count of selected tasks attributed to each model or provider token at `window.end_at`; unattributed tasks contribute no row rather than an invented `unknown` bucket. Existing breakdowns and metrics are unchanged, and no metric identifier or unit is added.
- Add the CLI `analytics-report --export <PATH>` and repeatable `--canary <VALUE>`: the export is the compact single-line `AnalyticsReadModel` JSON (no trailing newline) written only after `guarded_export` with the canary redactor and scanner confirms no change and no canary match; the target is checked for existence only after every check passed, created exclusively and removed if writing fails. With `--canary`, the complete rendered human or JSON output is guarded (bytes plus decoded JSON keys and values) before stdout or any export and a match refuses with `telemetry_redaction`, no stdout bytes and no file. A canary is refused rather than masked so no partially redacted analytics record is emitted.
- Keep the analytics view contract v1 and the WP13 UI binding out of this slice: the UI payload is a separate fixture contract (`schema_version` 1) and mapping the extended dimensions stays WP13 U5.

## Consequences

- Model and provider dimensions are task-attribution counts and filters over route rows only; per-model token, cost, cache or step attribution stays carried forward until a row links those records to a provider or model.
- Tasks without a recorded route row match no provider or model filter and appear in no model or provider breakdown row; this is visible as an absent row, not as `0` or `unknown`.
- The read model stays a derived, read-only projection: no schema, migration, event, writer, retention rule or duplicate table is added, and cost grows with the retained rows of the project.
- The export contains exactly the model keys and therefore no prompt, goal, output, note or reasoning content; the canary guard proves absence in export, database and WAL bytes for a canary stored through the supplied redactor and proves refusal on a positive control where the canary is stored as a route model.
- The WP13 UI must map per-label totals and the new dimensions when U5 binds the model; no UI or analytics view contract moves here.

## Alternatives rejected

- Attributing cost evidence or events to the latest selected model by assumption: the stored rows carry no such link, so that would invent attribution.
- A durable dimension or attribution table: a second copy of retained facts with its own migration, retention and consistency rules while every input is already stored.
- Adding new metric identifiers for route decisions or per-model tokens: the metric vocabulary is shared with the analytics view contract and would move the UI contract before WP13 binding.
- Masking a matched canary in the analytics output: a redacted analytics record would silently differ from the contract shape; the accepted usage-report rule refuses instead.
