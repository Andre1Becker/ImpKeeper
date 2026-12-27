# WP10 — Telemetry and analytics

- Status: In progress. Open remainder: remaining event/trace instrumentation; Model Performance Registry; analytics beyond the first project-window read model (other dimensions and metrics, export and canary guard, UI and product API binding); scheduled and automatic retention, deletion of non-event telemetry tables. Status history and per-slice evidence are in the [slice evidence](evidence/WP10-telemetry-analytics-slices.md#status-history).
- Dependencies: WP01 event envelope, event types, signed replay cursor, storage migrations and fixture layout; boundary telemetry already delivered by WP05, WP06 ([ADR 0048](../adr/0048-wp06-telemetry-boundary.md)), WP07 ([ADR 0052](../adr/0052-wp07-cache-inspector.md)), WP08 ([ADR 0058](../adr/0058-wp08-telemetry-boundary.md)) and WP09 ([ADR 0069](../adr/0069-wp09-provenance-registry-telemetry.md)); integration points in WP03, WP04, WP05, WP06, WP07, WP08 and WP09. Consumed by WP11 (Model Performance Registry, Round 22 Q271), WP12/WP13 (analytics view, historical ETA), WP14 (optimization evidence), Round 18 ETA (Q250, Q256), Round 24 recommendation history (Q292) and Round 26 compression-compatibility signal (read-only). The first slice is fixture-backed and needs no live accounts, providers, paid calls or remote deployment.
- Reviewer: owner for scope and budget; independent data-integrity and privacy review before trace, export and retention slices are accepted.

## Objective and non-goals

Provide event and trace schemas early, then instrument all modules, as required by the original project brief and [Round 10](../round-10-decisions.md) Q190: measure by project, task, attempt, session, agent, model, provider, tool, skill, workflow and phase — elapsed and waiting time, input/output/reasoning/cache tokens where reported, requested versus effective effort, measured versus estimated cost with pricing snapshot version, tool calls, errors, retries, timeouts, success rate, compressions, rotations, failovers, context utilization and outcome quality. Label every value `measured`/`provider-reported`, `calculated`, `estimated` or `unknown`; never store hidden chain-of-thought content; default collection keeps metadata and redacted values, not prompts or raw outputs. Own the **Model Performance Registry** as this package's data product (Round 22 Q271, [ADR 0086](../adr/0086-adaptive-intelligence-boundary.md)): workload-class records (Round 7 Q97) with evidence classes, samples, successes, failures, uncertainty, version and configuration context (Q101), plus estimate-versus-outcome confidence calibration (Round 22 Q282). Provide correlation IDs, tracing, session replay, filters, export, retention and deletion rules; dashboards and views are WP13.

Non-goals: no provider adapter, routing or scoring (WP03, WP06, WP11); no optimization proposal, adoption or rollback (WP14); no dashboard UI (WP13); no default collection of prompts or raw outputs; no external telemetry, cloud analytics or cross-project sharing unless the owner explicitly opts in (Round 7 Q115); no live provider accounts, credentials or paid calls; no second event stream beside the WP01 event envelope.

## Scope

Allowed files and tools before parallel work:

- A new versioned contract `docs/contracts/telemetry-contracts.md` recording, before parallel work: metric and trace record shapes, correlation IDs, label vocabulary (`measured`/`provider-reported`, `calculated`, `estimated`, `unknown`), pricing snapshot and cost rules, aggregation and comparison definitions, export format, retention and deletion semantics, redaction rules, the Model Performance Registry record shape and read interface for WP11, and the estimate/calibration record.
- Rust workspace changes in `impkeeper-core` (event types and metric labels), `impkeeper-storage` (registered SQLite migrations for metric/trace/registry records and retention), `impkeeper-orchestrator`, `impkeeper-providers`, `impkeeper-context`, `impkeeper-knowledge`, `impkeeper-extensions`, `impkeeper-runtime` (instrumentation gaps only) and `impkeeper-cli` (report, query and export commands plus fixture scenarios), with fail-closed schema guards, upgrade tests and contract fixtures.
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
- Third slice (configurable telemetry retention policy and deletion audit rows), WP10 scope item 4 first part: cap 8 agent-hours (this slice budgets a maximum of four agent-hours within that cap), €0 external spend, local fixtures and disposable SQLite databases only. Stop at the cap or if external access, credentials, spending, a new mandatory dependency or a broader schema change beyond the single new table would be needed.
- Later slices are budgeted separately before work starts; record actual wall-clock time, token use if the runtime exposes it (otherwise say so, do not estimate), cost and untested checks with each Result.
- No slice is authorized by this brief alone before its scope and budget are recorded in the brief.

## Slice proposal — project analytics read model

- Status: accepted 2026-12-27 under the standing owner approval; implemented and CI-recorded on master via `0d10567`, implementation CI run [52182755657](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52182755657) passed all four jobs; result and local gates are in the [slice evidence](evidence/WP10-telemetry-analytics-slices.md#accepted-slice--project-analytics-read-model-fixture-backed). [ADR 0187](../adr/0187-wp10-project-analytics-read-model.md), telemetry contract 4.
- Objective: the Q156 data side of scope item 4 as a read-only project read model with window, comparison, `task_status` filter, per-label totals and bounded drill-down, through storage, an orchestrator wrapper, `impkeeper analytics-report` and the `analytics-report` fixture scenario.
- Non-goals (carried forward): product API and UI binding with WP12 payload mapping; elapsed and waiting time; `worker_runs`, `optimization_proposals`, `resource_seconds` and model, provider, agent and skill attribution; other filter dimensions; export and `--canary`; scheduled retention and deletion of non-event tables; Model Performance Registry; live evidence; any schema, migration, event type, UI or product API change.
- Contract: [project analytics read model](../contracts/telemetry-contracts.md#project-analytics-read-model-v4).
- Allowed files: the telemetry modules of `impkeeper-core`, `-storage`, `-orchestrator` and `-cli` with their tests (including the CLI `telemetry_report.rs`, `telemetry_policy.rs` and `telemetry_prune.rs` contract text and the orchestrator telemetry tests), the telemetry contract version constant, the fixture scenario and its CI line, the telemetry contract and changelog, ADR 0187 and its index, this brief, its evidence and the WP10 roadmap row, and the telemetry contract literals in the live-run scripts `scripts/mvp/live-report.sh` and `scripts/mvp/live-isolation.sh`. No new crate or dependency.
- Budget: 4 agent-hours, EUR 0; local Rust, SQLite and Git with synthetic fixtures only.

| Acceptance check | Evidence |
|---|---|
| 11 categories in fixed order, fixed metric ids and units, explicit empty rows | core tests, fixture scenario |
| Labels never merge; `unknown` is `null`; no comparison list without a window | core, storage and fixture tests |
| Half-open windows, earlier comparison, hand-computed totals | storage test |
| Only `task_status`; other filters refused | core, storage and CLI tests |
| Drill-down at most 16 rows, deterministic truncation | core and storage tests |
| Isolation, tampering, overflow, read-only, canary absence | storage, CLI and fixture tests |
| CLI output, refusals and exit codes | real-process CLI test |

## Slice history

Accepted slice proposals and their results are recorded verbatim in the [WP10 slice evidence](evidence/WP10-telemetry-analytics-slices.md). New accepted slices add one line here and their detail there.

- [Accepted slice — minimal task trace and usage report (fixture-backed)](evidence/WP10-telemetry-analytics-slices.md#accepted-slice--minimal-task-trace-and-usage-report-fixture-backed)
- [Accepted slice — telemetry report, export and retention CLI (fixture-backed)](evidence/WP10-telemetry-analytics-slices.md#accepted-slice--telemetry-report-export-and-retention-cli-fixture-backed)
- [Accepted slice — configurable telemetry retention policy and deletion audit rows (fixture-backed)](evidence/WP10-telemetry-analytics-slices.md#accepted-slice--configurable-telemetry-retention-policy-and-deletion-audit-rows-fixture-backed)
- [Accepted slice — Explicit usage-report stdout canary (fixture-backed)](#accepted-slice--explicit-usage-report-stdout-canary)
- [Accepted slice — provider-reported token usage evidence](#accepted-slice--provider-reported-token-usage-evidence)
- [Accepted slice — out-of-order effective-clock telemetry](#accepted-slice--out-of-order-effective-clock-telemetry)
- [Accepted slice — project analytics read model (fixture-backed)](evidence/WP10-telemetry-analytics-slices.md#accepted-slice--project-analytics-read-model-fixture-backed)

## Result

Per-slice results are in the [slice evidence](evidence/WP10-telemetry-analytics-slices.md#result):

- [Minimal task trace and usage report result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP10-telemetry-analytics-slices.md#minimal-task-trace-and-usage-report-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Telemetry report, export and retention CLI result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP10-telemetry-analytics-slices.md#telemetry-report-export-and-retention-cli-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Configurable telemetry retention policy and deletion audit rows result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP10-telemetry-analytics-slices.md#configurable-telemetry-retention-policy-and-deletion-audit-rows-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)

## Accepted slice — Explicit usage-report stdout canary

- Status: accepted under the standing owner approval; fixture-backed, independently reviewed and CI-recorded on 2026-12-26. Addresses [WP15 live-path finding 6](evidence/WP15-integration-release-slices.md#mvp-live-evidence-preparation-result-fixture-backed-2026-12-25) under WP10's redaction acceptance criterion; no WP15 script or evidence changes. [Implementation CI 51912690878](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51912690878) on `ed72564` passed all four jobs (ui, checks, desktop, commit-policy).
- Contract: when `--canary` is present, validate the entire selected stdout report or trace (human or JSON) before emitting any of it or creating an export. Reuse export's refusal-on-redactor-change rule instead of masking identities or changing the report schema; check the exact rendered bytes too. A refusal emits only `telemetry_redaction`, not the offending value. Successful stdout and successful exports retain their existing formats. No guard is added without an explicit canary.
- Allowed scope: `impkeeper-cli` telemetry report and integration fixture, this brief and the telemetry contract. Tools: local Rust/SQLite and Git, synthetic fixtures only. Budget: 15 minutes, zero external spend, no live calls, credentials, dependency changes or remote writes. Local DCO commit only.
- Acceptance: reproduce the leak using the CLI fixture before changing production code; prove fail-closed stdout for report and trace in both formats, including an encoded canary; prove safe canaries leave stdout and exports unchanged; run focused Rust, formatting, diff and docs gates. Local fixture evidence does not close WP10 or a release gate.

### Local fixture result

- Against the base implementation (`0349951`), the two new `telemetry_cli` regressions each failed as expected (`cargo test --offline --locked -p impkeeper-cli --test telemetry_cli` with the respective test filter, exit `101`): unsafe output was printed and the process exited `0`, rather than refusing.
- After the fix, `cargo test --offline --locked -p impkeeper-cli --bin impkeeper --test telemetry_cli` passed (32 binary unit tests and 14 subprocess tests, exit `0`). The matrix covers raw, encoded, hyphen-leading and absent canaries, repeatable canaries, both views and formats, and unchanged successful stdout and export bytes. The presentation-only canary refuses before export creation. A unit test independently covers an escaped JSON value that the byte scan alone misses.
- Focused Clippy, workspace formatting, `git diff --check`, the `impkeeper-core` `docs_links` test, telemetry contract preservation against `0349951`, and the gitleaks candidate diff scan passed locally (exit `0`). The Rust code graph was refreshed locally.
- No schema or contract shape change. No live run or external spend; token use was not measured. This is fixture evidence only.
- **Independent review correction:** review found that `allow_hyphen_values` let a missing `--canary` value consume a following flag (`--json`, `--trace`, `--export=...`). Removed that parser option so malformed commands fail before database access (exit `2`); the explicit `--canary=-task` form remains covered by the canary matrix. The new `usage_report_canary_requires_a_value_before_other_flags` regression failed against `3be0ec1` with `error: telemetry_database` (exit `1`) and passed after the fix. `cargo test --locked --offline -p impkeeper-cli --test telemetry_cli` passed 15 tests; `cargo fmt --all --check` and `git diff --check` exited `0`. Re-review passed with Anthropic; implementation CI passed all four jobs. The contract now also documents `--canary=VALUE` for values that begin with a hyphen.

## Accepted slice — provider-reported token usage evidence

- Status: accepted 2026-12-26 under the standing owner approval; implementation CI run [51922601746](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51922601746) on `686d52a` passed (commit-policy, checks, ui and desktop jobs). One independent review failed with one important finding; the fix diff was checked by the coordinating session, not by a second independent review. Fixture evidence only, no live evidence. Part of scope item 2 (token fields of model requests); [ADR 0163](../adr/0163-wp10-provider-token-usage-evidence.md).
- Objective: `impkeeper run` and `serve` persist the token usage each provider turn reports (including failover route B and resumed tasks) as `cost_evidence_recorded` evidence, so `usage-report` shows token totals. Non-goals: prices or cost, cache observations, latency and other Q190 fields, adapters other than the OpenAI-compatible runner route, UI.
- Allowed scope: the orchestrator runner, the provider adapter's failed-turn usage, their tests and CLI loopback tests, version literals, the affected contracts and runbooks, ADR 0163 and this brief. Tools: local Rust, SQLite and Git with synthetic fixtures. Zero external spend; no live calls, credentials, new dependencies, migrations or remote writes.
- Budget: within the scope-item cap of 8 agent-hours; token use and wall-clock time of the implementation were not measured.
- Acceptance checks:
  - exactly one `provider_reported` record per turn with reported usage, none added by replay, approval resume, restart or checkpoint finalization;
  - `cost_label = unknown` with no cost or pricing; a turn without usage records nothing;
  - usage of a released-claim turn, or of a failed turn whose response body was received, is kept (a transport read failure loses it);
  - the usage record does not make the task's telemetry unreadable under an ahead clock watermark;
  - a refused write repeats no provider request or tool effect and is reported as `usage_unrecorded`;
  - `usage-report` shows the totals after real-process `run`, `serve` and route A to route B failover against the loopback provider.

### Local fixture result

- Red first: with only the tests and the `usage_unrecorded` field, seven of the new `headless_runner` tests and the three new `provider_tool_loop` usage tests failed (`missing_usage_records_nothing` passed by design); the provider error-path test failed before the adapter change.
- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`: exit 0.
- `cargo test --workspace --all-targets --locked --no-fail-fast`: 1583 passed, 0 failed, 0 ignored in 120 targets (includes `docs_links`). `cargo test --workspace --doc --locked` and `cargo build --workspace --release --locked`: exit 0.
- New tests: nine in `impkeeper-orchestrator` (`headless_runner`: once per turn and replay after reopen, missing usage, failing turn, broken stream, approval resume, resumed continuation, refused write, inconsistent counts; `control_races`: released claim), one in `impkeeper-providers` and three real-process CLI tests (`run`, `serve`, route A to route B).
- CI fixture commands from `ci.yml` (migration/replay, doctor, security, provider, runtime, orchestrator scenarios, live-call guard) and `cargo deny check`: passed locally.
- `ui/` is unchanged (its event list already contains `cost_evidence_recorded`), so UI and desktop gates were not run.
- Review fixes (2026-12-26): the regression test with a watermark 5 s ahead failed with `telemetry_payload` before the fix (the other 40 `headless_runner` tests passed); the usage record now uses the raw clock and leaves the watermark unchanged. Added the `usage_unrecorded_label` outcome key and tests for checkpoint finalization and for the unrecorded count across failover. After the fixes: fmt, clippy, 1583 workspace tests in 120 targets, doctests, release build, the 79 `ci.yml` fixture commands and `cargo deny check` passed locally.
- Open from the review fixes: other effective-clock events can still make `usage-report` refuse a task under an ahead watermark (reproduced with a temporary probe on route A to route B failover; resolved by [ADR 0164](../adr/0164-wp10-out-of-order-clock-telemetry.md) below); `usage_unrecorded` is lost when the invocation ends in an error; a transport read failure loses that turn's usage.
- Versions: runner contract 31 to 32, provider contract 5 to 6; telemetry and quota/failover contract versions, schema and event types unchanged.
- Open: a process that dies between the response and the append loses that record; `usage_unrecorded` is not durable; no price snapshot, so cost stays `unknown`. Fixture evidence only; no live call.

## Accepted slice — out-of-order effective-clock telemetry

- Status: accepted 2026-12-26 under the standing owner approval; fixture-backed, two independent review rounds with findings fixed, and implementation CI run [51928678084](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51928678084) on `04fdb00` passed (commit-policy, checks, ui and desktop jobs). Addresses the open [ADR 0163](../adr/0163-wp10-provider-token-usage-evidence.md) finding and the removed `docs/mvp-task-list.md` open point. [ADR 0164](../adr/0164-wp10-out-of-order-clock-telemetry.md).
- Objective: `impkeeper usage-report` (report, `--trace`, export and the storage/orchestrator read APIs) stays readable when the forward-only clock watermark is ahead of the system clock and effective-clock writers (quota wait, failover decision/application, handover attempt, resume) have stamped stored rows ahead of later raw-clock rows. Non-goals: changing writer clocks, weakening clock-watermark quota/breaker/emergency gates, timestamps rewriting, schema, event type, UI or contract versions.
- Decision: keep every writer on the gate clock; make readers order events by `seq` and tolerate non-monotonic event timestamps, derive the status timeline from a running maximum timestamp so waiting intervals never overlap (total waiting ≤ elapsed) and allow a handover attempt with `ended_at < created_at`; keep sequence positivity, negative timestamps, payload validation and the prune non-prefix boundary refusal fail-closed. Inventory of effective-clock writers and monotonic readers is in ADR 0164.
- Allowed scope: `impkeeper-storage` `task_telemetry` reader and its tests, the orchestrator failover regression test, ADR 0164 and the ADR index, the telemetry and quota/failover contracts, this brief and `docs/mvp-task-list.md`. Tools: local Rust/SQLite/Git with synthetic fixtures. Zero external spend; no live calls, dependencies, migrations, schema changes or remote writes.
- Budget: within the scope-item cap of 8 agent-hours; wall-clock time and token use were not measured.
- Acceptance checks:
  - the route A to route B failover regression with the watermark 5 s ahead fails with `telemetry_payload` before the fix and passes after, with `usage-report`, trace and export succeeding and the watermark unchanged;
  - already stored out-of-order event, status-interval and handover-attempt rows stay readable;
  - existing watermark, quota-window and emergency-stop tests still pass;
  - `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, workspace tests and the `ci.yml` fixture commands pass;
  - independent review findings fixed, branch pushed, CI green.

### Local fixture result

- Red first: `failover_under_an_ahead_clock_watermark_keeps_the_task_reportable` in `crates/impkeeper-orchestrator/tests/runner_failover.rs` failed against `31508bf` with `Storage(Quota("telemetry_payload"))` at `task_usage_report` (exit `101`); the stored stream assertion confirms the failover decision/application events carry the watermark-ahead effective stamp and later runner events the raw clock.
- Green after the reader change: the same regression passed (`runner_failover`: 35 passed, 0 failed); focused `task_telemetry` (18 passed), `health_clock_gates` (8 passed) and `telemetry_cli` (15 passed) tests passed locally. The new storage tests cover stored out-of-order event, status-interval and handover-attempt rows, a positive out-of-order waiting case (approval 50 s + paused 60 s = 110 s, not the overlapping 120 s), and negative tamper cases for event timestamp, attempt `created_at`/`ended_at` and delegation finish-before-start.
- Review fixes (2026-12-26): the first review requested changes because a per-interval clamp could double-count overlapping waiting intervals; the status timeline now derives each transition from the running maximum timestamp in `seq` order (intervals partition the span, total waiting ≤ elapsed), the out-of-order tests pin the decreasing stream and handover-attempt premise, assert the documented attempt/session timestamp-rule limitation and non-event phase rule, and the stale `record_cost_evidence` comment and ADR 0163/provider-slice open notes were updated. A focused re-review asked for three minor clarifications (phase lookup uses recorded transition timestamps, a positive waiting-after-overlap test, refreshed counts); all fixed.
- Local gates after the review fixes and the rebase onto `origin/master` `ec684b8`: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --workspace --all-targets --locked --no-fail-fast` (1586 passed, 0 failed, 120 targets), `cargo build --workspace --release --locked`, the `ci.yml` checks-job fixture commands (migration/replay, doctor, security, provider, live-smoke, subscription, runtime and orchestrator scenarios, live-call guard, license/advisory and desktop-wrapper deny checks) and `cargo deny check` passed locally (exit `0`). `ui/` is unchanged, so UI/desktop jobs were not run locally.
- Schema, event types, writer clocks, UI and contract versions are unchanged.
