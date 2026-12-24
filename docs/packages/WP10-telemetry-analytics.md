# WP10 — Telemetry and analytics

- Status: in progress — the [minimal task trace and usage report (fixture-backed)](evidence/WP10-telemetry-analytics-slices.md#accepted-slice--minimal-task-trace-and-usage-report-fixture-backed) slice (telemetry contract 1, ADR 0135) is accepted 2026-12-24 under the standing owner approval with local fixture/gate evidence and passing implementation CI run [51488020315](https://github.com/Andre1Becker/SynapBench/actions/runs/51488020315) on `8060410`; acceptance-commit CI run [51490778587](https://github.com/Andre1Becker/SynapBench/actions/runs/51490778587) on `d77c25d` passed (commit-policy, ui, desktop and checks jobs all succeeded). The [telemetry report, export and retention CLI (fixture-backed)](evidence/WP10-telemetry-analytics-slices.md#accepted-slice--telemetry-report-export-and-retention-cli-fixture-backed) slice (second slice, telemetry contract 2, ADR 0136) is accepted 2026-12-24 under the standing owner approval with local fixture/gate evidence and passing implementation CI run [51499393790](https://github.com/Andre1Becker/SynapBench/actions/runs/51499393790) on `a39177b`; acceptance-commit CI run [51502080576](https://github.com/Andre1Becker/SynapBench/actions/runs/51502080576) on `a9d143d` passed (commit-policy, ui, desktop and checks jobs all succeeded). Open remainder: event/trace instrumentation across WP03–09; Model Performance Registry; analytics aggregation contracts; configurable retention policies and deletion audit rows; analytics UI stays with WP13. The full status history and per-slice evidence are in the [slice evidence](evidence/WP10-telemetry-analytics-slices.md#status-history).
- Dependencies: WP01 event envelope, event types, signed replay cursor, storage migrations and fixture layout; boundary telemetry already delivered by WP05, WP06 ([ADR 0048](../adr/0048-wp06-telemetry-boundary.md)), WP07 ([ADR 0052](../adr/0052-wp07-cache-inspector.md)), WP08 ([ADR 0058](../adr/0058-wp08-telemetry-boundary.md)) and WP09 ([ADR 0069](../adr/0069-wp09-provenance-registry-telemetry.md)); integration points in WP03, WP04, WP05, WP06, WP07, WP08 and WP09. Consumed by WP11 (Model Performance Registry, Round 22 Q271), WP12/WP13 (analytics view, historical ETA), WP14 (optimization evidence), Round 18 ETA (Q250, Q256), Round 24 recommendation history (Q292) and Round 26 compression-compatibility signal (read-only). The first slice is fixture-backed and needs no live accounts, providers, paid calls or remote deployment.
- Reviewer: owner for scope and budget; independent data-integrity and privacy review before trace, export and retention slices are accepted.

## Objective and non-goals

Provide event and trace schemas early, then instrument all modules, as required by the original project brief and [Round 10](../round-10-decisions.md) Q190: measure by project, task, attempt, session, agent, model, provider, tool, skill, workflow and phase — elapsed and waiting time, input/output/reasoning/cache tokens where reported, requested versus effective effort, measured versus estimated cost with pricing snapshot version, tool calls, errors, retries, timeouts, success rate, compressions, rotations, failovers, context utilization and outcome quality. Label every value `measured`/`provider-reported`, `calculated`, `estimated` or `unknown`; never store hidden chain-of-thought content; default collection keeps metadata and redacted values, not prompts or raw outputs. Own the **Model Performance Registry** as this package's data product (Round 22 Q271, [ADR 0086](../adr/0086-adaptive-intelligence-boundary.md)): workload-class records (Round 7 Q97) with evidence classes, samples, successes, failures, uncertainty, version and configuration context (Q101), plus estimate-versus-outcome confidence calibration (Round 22 Q282). Provide correlation IDs, tracing, session replay, filters, export, retention and deletion rules; dashboards and views are WP13.

Non-goals: no provider adapter, routing or scoring (WP03, WP06, WP11); no optimization proposal, adoption or rollback (WP14); no dashboard UI (WP13); no default collection of prompts or raw outputs; no external telemetry, cloud analytics or cross-project sharing unless the owner explicitly opts in (Round 7 Q115); no live provider accounts, credentials or paid calls; no second event stream beside the WP01 event envelope.

## Scope

Allowed files and tools before parallel work:

- A new versioned contract `docs/contracts/telemetry-contracts.md` recording, before parallel work: metric and trace record shapes, correlation IDs, label vocabulary (`measured`/`provider-reported`, `calculated`, `estimated`, `unknown`), pricing snapshot and cost rules, aggregation and comparison definitions, export format, retention and deletion semantics, redaction rules, the Model Performance Registry record shape and read interface for WP11, and the estimate/calibration record.
- Rust workspace changes in `synapbench-core` (event types and metric labels), `synapbench-storage` (registered SQLite migrations for metric/trace/registry records and retention), `synapbench-orchestrator`, `synapbench-providers`, `synapbench-context`, `synapbench-knowledge`, `synapbench-extensions`, `synapbench-runtime` (instrumentation gaps only) and `synapbench-cli` (report, query and export commands plus fixture scenarios), with fail-closed schema guards, upgrade tests and contract fixtures.
- Consumes and extends existing boundary telemetry (ADR 0048, 0052, 0058, 0069); no duplicate event or table beside the recorded boundary contracts.
- Recorded fixtures under `fixtures/`, CI workflow wiring and docs-link checks; documentation and ADR updates where a decision lands.
- Edits to this brief, [`docs/packages/README.md`](README.md), the roadmap, work plan and new ADR(s).
- Tools: local Rust/SQLite/Git toolchain, injected clocks, local fixtures, disposable databases, secret-scan and license checks. No live accounts, credentials, paid calls, runtime network egress, external telemetry, schedules or background monitors.

Scope items, each budgeted separately:

1. **Fixture-backed telemetry contract, minimal task trace and usage report (first slice).** Deliver `docs/contracts/telemetry-contracts.md`, correlation-ID tracing of a complete fixture task across its phases and subagents, a usage report over recorded fixtures, accurate aggregation with measured-versus-estimated labels, redaction and export checks, and a fixture retention/deletion path. No UI, no registry scoring, no live calls.
2. **Instrumentation across WP03–09.** Close measurement gaps against Round 10 Q190: model requests and token/cache fields, tools and workers, context/compression/cache, retrieval and indexing, extension operations, quota/cost and failover, ETA basis changes (Round 18 Q250) and pre-execution estimates (Round 22 Q282).
3. **Model Performance Registry.** Per-workload-class records with samples, outcomes, failures, retries, difficulty, age, version, configuration and uncertainty (Q101), read interface for WP11, project-scoped by default; unverified or uncalibrated entries are labelled and never act as a gate.
4. **Analytics aggregation, filtering, comparison, export, retention and deletion.** Aggregation definitions for overview, tasks, models, providers, agents, context, skills, tools, financial and optimization views (Q156 data side), comparison periods and drill-down queries, configurable retention and deletion, project isolation and canary checks.
5. **Read models for other packages.** Historical ETA basis (WP12, Round 18), compression-compatibility signal (Round 26, read-only), recommendation history and calibration (Round 24 Q292, WP11) — data only; presentation belongs to WP11/WP12/WP13.

## Acceptance tests

Every row is exercised on recorded fixtures with an injected clock unless labelled build or live; fixture, build and live evidence stay separate, and nothing here is a result yet.

| Criterion | Observable check |
|---|---|
| Complete task trace (project brief, [work plan](../work-plan/telemetry.md)) | One fixture task emits a linked trace across request, tool, phase, attempt, task, subagent and workflow levels with stable correlation IDs; every required measurement from Q190 is present and labelled; no hidden chain-of-thought content or raw prompt/output body is stored by default. |
| Accurate aggregation and labels (project brief, Q190) | Aggregates over fixture events match hand-computed totals; measured/provider-reported, calculated, estimated and unknown values never collapse into one another; cost carries currency and pricing snapshot version; estimate-versus-outcome calibration is computed and reported per workload class (Q282) without uncalibrated confidence acting as a gate. |
| Model Performance Registry (Q271, Q97, Q101) | Registry records are project-scoped with samples, successes, partial results, failures and uncertainty; evidence classes stay distinct; version and configuration context is recorded; WP11 reads the registry through the agreed contract; no component both selects and persists changes (ADR 0086). |
| Redaction, retention and isolation ([work plan](../work-plan/adaptive-routing.md), Q115) | Canary secrets never appear in storage, events, reports or exports; retention expiry and owner deletion remove the records; cross-project aggregation stays off unless explicitly enabled; exported fields carry no other project's data. |
| Export and dashboards boundary (Q156) | Export produces the documented fields and format; querying the report creates no model request; UI view rendering is deferred to WP13. |
| Contracts and evidence | `docs/contracts/telemetry-contracts.md`, ADR(s), brief result, migration upgrade tests and docs-link checks are updated; every claimed check names the executed command or manual review; default CI makes no live provider call. |

## Budget

- First slice (fixture-backed telemetry contract, minimal task trace and usage report), WP10 scope item 1: cap 8 agent-hours (this slice budgets a maximum of four agent-hours within that cap), €0 external spend, local fixtures and pinned package downloads only. Stop for owner review at the cap or if external access, credentials, spending, remote deployment or a new mandatory runtime dependency would be needed.
- Later slices are budgeted separately before work starts; record actual wall-clock time, token use if the runtime exposes it (otherwise say so, do not estimate), cost and untested checks with each Result.
- No slice is authorized by this brief alone before its scope and budget are recorded in the brief.

## Slice history

Accepted slice proposals and their results are recorded verbatim in the [WP10 slice evidence](evidence/WP10-telemetry-analytics-slices.md). New accepted slices add one line here and their detail there.

- [Accepted slice — minimal task trace and usage report (fixture-backed)](evidence/WP10-telemetry-analytics-slices.md#accepted-slice--minimal-task-trace-and-usage-report-fixture-backed)
- [Accepted slice — telemetry report, export and retention CLI (fixture-backed)](evidence/WP10-telemetry-analytics-slices.md#accepted-slice--telemetry-report-export-and-retention-cli-fixture-backed)

## Result

Per-slice results are in the [slice evidence](evidence/WP10-telemetry-analytics-slices.md#result):

- [Minimal task trace and usage report result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP10-telemetry-analytics-slices.md#minimal-task-trace-and-usage-report-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Telemetry report, export and retention CLI result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP10-telemetry-analytics-slices.md#telemetry-report-export-and-retention-cli-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)