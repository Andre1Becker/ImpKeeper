# ADR 0187 — WP10 project analytics read model

- Status: accepted 2026-12-27 under the standing owner approval; fixture evidence recorded in the [WP10 slice evidence](../packages/evidence/WP10-telemetry-analytics-slices.md#accepted-slice--project-analytics-read-model-fixture-backed); implementation CI run [52182755657](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52182755657) on `0d10567` passed all four jobs
- Decision scope: WP10 scope item 4 (analytics data side), telemetry contract 4; SQLite schema 43, event types and product API unchanged
- Related: [telemetry contracts](../contracts/telemetry-contracts.md#project-analytics-read-model-v4), [analytics view contracts](../contracts/analytics-view-contracts.md), [WP10 brief](../packages/WP10-telemetry-analytics.md), [Round 9 decisions](../round-9-decisions.md), [ADR 0147](0147-wp12-analytics-management-view.md)

## Context

Q156 asks for analytics over overview, tasks, models, providers, agents, context, skills, tools, financial, optimization and system resource use. The WP12 view renders a fixture payload of that shape, but nothing derives it from recorded telemetry. The retained rows attribute events, attempts, step outcomes, rotations and cost evidence to a project and task, not reliably to a provider, model, agent, tool or extension.

## Decision

- Derive the model on request in `impkeeper-storage` from existing rows, for one project and a half-open time window with an optional earlier comparison window.
- Reuse the metric identifiers and units of the analytics view contract so a later binding needs no translation.
- Keep one total per evidence label. A metric is a list, not the single labelled value of the view payload.
- Emit only metrics that recorded rows support. Categories without a source stay present and empty.
- Support only the `task_status` filter and refuse the other dimensions, so a filter is never silently ignored.
- Never add amounts of different currencies. Financial breakdown keys are `<currency>:<label>`, so estimated, calculated and provider-reported amounts of one currency stay apart.
- Derive the cache hit rate from `measured`, else `provider_reported`, evidence; never from estimates.

## Consequences

- The model is not the WP12 parser payload: a binding must map per-label lists to it and decide how to present mixed labels.
- Retention pruning lowers counts; a `0` is not a claim about pruned activity.
- One malformed row of any task in a project fails the whole report.
- Every call reads all retained rows of the project; there is no row cap or paging.
- Elapsed and waiting time, attribution metrics, other filter dimensions, export with a canary guard and the product API and UI binding remain open.

## Alternatives rejected

- One mixed total per metric: hides which part is estimated or provider-reported.
- A new aggregation table or schema change: a second copy of retained data with its own retention and consistency rules.
- Attribution by scanning prompts or raw outputs: not collected by default, and content must not enter telemetry.
