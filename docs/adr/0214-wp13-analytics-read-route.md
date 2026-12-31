# ADR 0214 — Project analytics read model behind an owner-only product API read route served verbatim

- Status: accepted partial (standing owner approval for beta U5; fixture/loopback evidence 2026-12-31; implementation `a620eee0`, CI run 52984722880)
- Decision scope: WP13/WP12/WP10 beta U5; product API contract 31, interface contract 64; telemetry contract 9 and no schema change

## Context

WP10 D6 accepted the project analytics read model (telemetry contract 9): `Database::project_analytics_read_model` (`crates/impkeeper-storage/src/task_telemetry.rs`) derives a read-only, project-scoped projection with a half-open window, an optional earlier comparison window, up to 8 filters (`provider`, `model`, `task_status`, `task`), 11 fixed categories with per-label metric totals and up to 16 breakdown rows each, and the `impkeeper analytics-report` CLI with `--json`, `--export` and `--canary`. The model is labelled per the five-value telemetry vocabulary, `unknown` carries `null` and is never rendered as `0`, and the contract carries the product API and UI binding forward.

The Workbench analytics view (`AnalyticsView.tsx`) is fixture-only and consumes a different shape: analytics-view contract v1 with a single evidence label and value per metric, a `schema_version = 1` key and a UI-defined filter vocabulary. The WP10 model reports per-label totals lists (`measured`, `provider_reported`, `calculated`, `estimated`, `unknown`) and a `contract_version = 9`. Mapping the WP10 model into the v1 fixture payload would either lose the per-label totals or invent a new mapping contract, and no other product API route exposes analytics today.

## Decision

- Product API contract 31 adds a read-only project route `GET /api/v1/projects/{project}/analytics`. Its response is the exact three-key wrapper `{contract_version: 31, project_id, report}` where `report` is the telemetry-contract-9 `AnalyticsReadModel` serialized verbatim; `report.project_id` must equal the path project and `report.validate()` must pass before the body is sent.
- Request inputs mirror the accepted CLI read inputs as a fixed query grammar: required `window_start` and `window_end` (canonical non-negative decimal unix seconds), optional `comparison_start` and `comparison_end` (both or neither), and repeatable `filter=DIMENSION=VALUE` rows (at most 8, strictly ordered as the model requires). Any unknown key, missing bound, duplicate single-valued key, malformed integer, malformed filter, percent-encoded byte or over-bound query is `400 invalid_query`; core request validation failures map to the same fixed label. `captured_at` is taken from the service clock, never from the query.
- Authority is the accepted owner-session read boundary: active `owner` role (`403 owner_required`), the inherited `allowed_projects` check, an empty-or-valid query only, the read-path allowlist so a `product_read_only` service serves the `GET`, and `503 source_unavailable` (blocked audit row) without a source, on a source failure, on a drifted or invalid report, on a report whose project differs, or when the configured redactor would change the body. Allowed reads add no audit row.
- The live view mirrors the wire shape instead of the fixture view: `ui/packages/design-system/src/live-analytics.ts` parses the exact wrapper and model fail-closed with a project-echo check, and a `LiveAnalytics` inspector panel takes explicit window, comparison and filter inputs and renders the model verbatim. The analytics-view contract v1 fixture view and its parser stay unchanged; no mapping to the v1 payload is claimed.
- The route adds no query, aggregation, stored shape, migration, event type, crate or dependency: it calls the accepted storage reader and returns its validated output.

## Consequences

- The Workbench gains a live analytics read with drill-down (breakdown rows), compare (comparison totals), filter (query filters) and window selection over the accepted data contract, while export stays the CLI `--export` surface.
- Product API moves from 30 to 31 so every response reports 31 and the UI mirror `LIVE_PRODUCT_API_CONTRACT_VERSION` moves with it; interface contract 64 records the new client and panel.
- The route's cost grows with the retained rows of the project (the storage reader has no paging or row cap); a row or time bound, per-model/per-provider attribution, elapsed/waiting/worker metrics and the v1 fixture mapping stay open with the telemetry contract's D6 carried-forward list.
- The other U5 surfaces (context, compression compatibility, subagents, waits, ETA) have no accepted product API shape and stay open; the row stays partial.
