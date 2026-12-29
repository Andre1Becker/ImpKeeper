# Scope and budget

[WP10-telemetry-analytics](../WP10-telemetry-analytics.md)

## Objective and non-goals

Provide event and trace schemas early, then instrument all modules, as required by the original project brief and [Round 10](../../round-10-decisions.md) Q190: measure by project, task, attempt, session, agent, model, provider, tool, skill, workflow and phase — elapsed and waiting time, input/output/reasoning/cache tokens where reported, requested versus effective effort, measured versus estimated cost with pricing snapshot version, tool calls, errors, retries, timeouts, success rate, compressions, rotations, failovers, context utilization and outcome quality. Label every value `measured`/`provider-reported`, `calculated`, `estimated` or `unknown`; never store hidden chain-of-thought content; default collection keeps metadata and redacted values, not prompts or raw outputs. Own the **Model Performance Registry** as this package's data product (Round 22 Q271, [ADR 0086](../../adr/0086-adaptive-intelligence-boundary.md)): workload-class records (Round 7 Q97) with evidence classes, samples, successes, failures, uncertainty, version and configuration context (Q101), plus estimate-versus-outcome confidence calibration (Round 22 Q282). Provide correlation IDs, tracing, session replay, filters, export, retention and deletion rules; dashboards and views are WP13.

Non-goals: no provider adapter, routing or scoring (WP03, WP06, WP11); no optimization proposal, adoption or rollback (WP14); no dashboard UI (WP13); no default collection of prompts or raw outputs; no external telemetry, cloud analytics or cross-project sharing unless the owner explicitly opts in (Round 7 Q115); no live provider accounts, credentials or paid calls; no second event stream beside the WP01 event envelope.

## Scope

Allowed files and tools before parallel work:

- A new versioned contract `docs/contracts/telemetry-contracts.md` recording, before parallel work: metric and trace record shapes, correlation IDs, label vocabulary (`measured`/`provider-reported`, `calculated`, `estimated`, `unknown`), pricing snapshot and cost rules, aggregation and comparison definitions, export format, retention and deletion semantics, redaction rules, the Model Performance Registry record shape and read interface for WP11, and the estimate/calibration record.
- Rust workspace changes in `impkeeper-core` (event types and metric labels), `impkeeper-storage` (registered SQLite migrations for metric/trace/registry records and retention), `impkeeper-orchestrator`, `impkeeper-providers`, `impkeeper-context`, `impkeeper-knowledge`, `impkeeper-extensions`, `impkeeper-runtime` (instrumentation gaps only) and `impkeeper-cli` (report, query and export commands plus fixture scenarios), with fail-closed schema guards, upgrade tests and contract fixtures.
- Consumes and extends existing boundary telemetry (ADR 0048, 0052, 0058, 0069); no duplicate event or table beside the recorded boundary contracts.
- Recorded fixtures under `fixtures/`, CI workflow wiring and docs-link checks; documentation and ADR updates where a decision lands.
- Edits to this brief, [`docs/packages/README.md`](../README.md), the roadmap, work plan and new ADR(s).
- Tools: local Rust/SQLite/Git toolchain, injected clocks, local fixtures, disposable databases, secret-scan and license checks. No live accounts, credentials, paid calls, runtime network egress, external telemetry, schedules or background monitors.

Scope items, each budgeted separately:

1. **Fixture-backed telemetry contract, minimal task trace and usage report (first slice).** Deliver `docs/contracts/telemetry-contracts.md`, correlation-ID tracing of a complete fixture task across its phases and subagents, a usage report over recorded fixtures, accurate aggregation with measured-versus-estimated labels, redaction and export checks, and a fixture retention/deletion path. No UI, no registry scoring, no live calls.
2. **Instrumentation across WP03–09.** Close measurement gaps against Round 10 Q190: model requests and token/cache fields, tools and workers, context/compression/cache, retrieval and indexing, extension operations, quota/cost and failover, ETA basis changes (Round 18 Q250) and pre-execution estimates (Round 22 Q282).
3. **Model Performance Registry.** Per-workload-class records with samples, outcomes, failures, retries, difficulty, age, version, configuration and uncertainty (Q101), read interface for WP11, project-scoped by default; unverified or uncalibrated entries are labelled and never act as a gate.
4. **Analytics aggregation, filtering, comparison, export, retention and deletion.** Aggregation definitions for overview, tasks, models, providers, agents, context, skills, tools, financial and optimization views (Q156 data side), comparison periods and drill-down queries, configurable retention and deletion, project isolation and canary checks.
5. **Read models for other packages.** Historical ETA basis (WP12, Round 18), compression-compatibility signal (Round 26, read-only), recommendation history and calibration (Round 24 Q292, WP11) — data only; presentation belongs to WP11/WP12/WP13.

## Budget

- First slice (fixture-backed telemetry contract, minimal task trace and usage report), WP10 scope item 1: cap 8 agent-hours (this slice budgets a maximum of four agent-hours within that cap), €0 external spend, local fixtures and pinned package downloads only. Stop for owner review at the cap or if external access, credentials, spending, remote deployment or a new mandatory runtime dependency would be needed.
- Third slice (configurable telemetry retention policy and deletion audit rows), WP10 scope item 4 first part: cap 8 agent-hours (this slice budgets a maximum of four agent-hours within that cap), €0 external spend, local fixtures and disposable SQLite databases only. Stop at the cap or if external access, credentials, spending, a new mandatory dependency or a broader schema change beyond the single new table would be needed.
- Later slices are budgeted separately before work starts; record actual wall-clock time, token use if the runtime exposes it (otherwise say so, do not estimate), cost and untested checks with each Result.
- No slice is authorized by this brief alone before its scope and budget are recorded in the brief.
