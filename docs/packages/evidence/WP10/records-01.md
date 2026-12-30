# WP10 · Records 01

[Index](../../WP10-telemetry-analytics.md) · [Next](records-02.md)

## Slice proposal — project analytics read model

- Status: accepted 2026-12-27 under the standing owner approval; implemented and CI-recorded on master via `0d10567`, implementation CI run [52182755657](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52182755657) passed all four jobs; result and local gates are in the [slice evidence](evidence-04.md#accepted-slice--project-analytics-read-model-fixture-backed). [ADR 0187](../../../adr/0187-wp10-project-analytics-read-model.md), telemetry contract 4.
- Objective: the Q156 data side of scope item 4 as a read-only project read model with window, comparison, `task_status` filter, per-label totals and bounded drill-down, through storage, an orchestrator wrapper, `impkeeper analytics-report` and the `analytics-report` fixture scenario.
- Non-goals (carried forward): product API and UI binding with WP12 payload mapping; elapsed and waiting time; `worker_runs`, `optimization_proposals`, `resource_seconds` and model, provider, agent and skill attribution; other filter dimensions; export and `--canary`; scheduled retention and deletion of non-event tables; Model Performance Registry; live evidence; any schema, migration, event type, UI or product API change.
- Contract: [project analytics read model](../../../contracts/telemetry-contracts.md#project-analytics-read-model-v4).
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

Accepted slice proposals and their results are recorded verbatim in the [WP10 slice evidence](../WP10-telemetry-analytics-slices.md). New accepted slices add one line here and their detail there.

- [Accepted slice — minimal task trace and usage report (fixture-backed)](evidence-01.md#accepted-slice--minimal-task-trace-and-usage-report-fixture-backed)
- [Accepted slice — telemetry report, export and retention CLI (fixture-backed)](evidence-02.md#accepted-slice--telemetry-report-export-and-retention-cli-fixture-backed)
- [Accepted slice — configurable telemetry retention policy and deletion audit rows (fixture-backed)](evidence-03.md#accepted-slice--configurable-telemetry-retention-policy-and-deletion-audit-rows-fixture-backed)
- [Accepted slice — Explicit usage-report stdout canary (fixture-backed)](#accepted-slice--explicit-usage-report-stdout-canary)
- [Accepted slice — provider-reported token usage evidence](records-02.md#accepted-slice--provider-reported-token-usage-evidence)
- [Accepted slice — out-of-order effective-clock telemetry](records-02.md#accepted-slice--out-of-order-effective-clock-telemetry)
- [Accepted slice — project analytics read model (fixture-backed)](evidence-04.md#accepted-slice--project-analytics-read-model-fixture-backed)
- [Partial slice — D4 trace WP03–09 evidence, missing evidence and retry reconciliation (fixture-backed)](records-03.md#slice-proposal--d4-trace-wp0309-evidence-missing-evidence-and-retry-reconciliation)
- [Accepted slice — Model Performance Registry (beta D5, fixture-backed)](records-04.md#slice-proposal--d5-workload-class-performance-records-model-performance-registry)
- [Accepted slice — analytics provider/model/task dimensions and redacted export (beta D6, fixture-backed)](records-05.md#slice-proposal--d6-modelprovidertask-analytics-dimensions-and-redacted-export)
- [Accepted slice — non-event telemetry retention and opt-in schedule (beta D7, fixture-backed)](records-06.md#result-accepted-with-fixture-evidence)

## Result

Per-slice results are in the [slice evidence](evidence-04.md#result):

- [Minimal task trace and usage report result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence-02.md#minimal-task-trace-and-usage-report-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Telemetry report, export and retention CLI result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence-03.md#telemetry-report-export-and-retention-cli-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Configurable telemetry retention policy and deletion audit rows result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence-04.md#configurable-telemetry-retention-policy-and-deletion-audit-rows-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)

## Accepted slice — Explicit usage-report stdout canary

- Status: accepted under the standing owner approval; fixture-backed, independently reviewed and CI-recorded on 2026-12-26. Addresses [WP15 live-path finding 6](../WP15/evidence-02.md#mvp-live-evidence-preparation-result-fixture-backed-2026-12-25) under WP10's redaction acceptance criterion; no WP15 script or evidence changes. [Implementation CI 51912690878](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51912690878) on `ed72564` passed all four jobs (ui, checks, desktop, commit-policy).
- Contract: when `--canary` is present, validate the entire selected stdout report or trace (human or JSON) before emitting any of it or creating an export. Reuse export's refusal-on-redactor-change rule instead of masking identities or changing the report schema; check the exact rendered bytes too. A refusal emits only `telemetry_redaction`, not the offending value. Successful stdout and successful exports retain their existing formats. No guard is added without an explicit canary.
- Allowed scope: `impkeeper-cli` telemetry report and integration fixture, this brief and the telemetry contract. Tools: local Rust/SQLite and Git, synthetic fixtures only. Budget: 15 minutes, zero external spend, no live calls, credentials, dependency changes or remote writes. Local DCO commit only.
- Acceptance: reproduce the leak using the CLI fixture before changing production code; prove fail-closed stdout for report and trace in both formats, including an encoded canary; prove safe canaries leave stdout and exports unchanged; run focused Rust, formatting, diff and docs gates. Local fixture evidence does not close WP10 or a release gate.

### Local fixture result

- Against the base implementation (`0349951`), the two new `telemetry_cli` regressions each failed as expected (`cargo test --offline --locked -p impkeeper-cli --test telemetry_cli` with the respective test filter, exit `101`): unsafe output was printed and the process exited `0`, rather than refusing.
- After the fix, `cargo test --offline --locked -p impkeeper-cli --bin impkeeper --test telemetry_cli` passed (32 binary unit tests and 14 subprocess tests, exit `0`). The matrix covers raw, encoded, hyphen-leading and absent canaries, repeatable canaries, both views and formats, and unchanged successful stdout and export bytes. The presentation-only canary refuses before export creation. A unit test independently covers an escaped JSON value that the byte scan alone misses.
- Focused Clippy, workspace formatting, `git diff --check`, the `impkeeper-core` `docs_links` test, telemetry contract preservation against `0349951`, and the gitleaks candidate diff scan passed locally (exit `0`). The Rust code graph was refreshed locally.
- No schema or contract shape change. No live run or external spend; token use was not measured. This is fixture evidence only.
- **Independent review correction:** review found that `allow_hyphen_values` let a missing `--canary` value consume a following flag (`--json`, `--trace`, `--export=...`). Removed that parser option so malformed commands fail before database access (exit `2`); the explicit `--canary=-task` form remains covered by the canary matrix. The new `usage_report_canary_requires_a_value_before_other_flags` regression failed against `3be0ec1` with `error: telemetry_database` (exit `1`) and passed after the fix. `cargo test --locked --offline -p impkeeper-cli --test telemetry_cli` passed 15 tests; `cargo fmt --all --check` and `git diff --check` exited `0`. Re-review passed with Anthropic; implementation CI passed all four jobs. The contract now also documents `--canary=VALUE` for values that begin with a hyphen.
