# WP10 · Records 02

[Previous](records-01.md) · [Index](../../WP10-telemetry-analytics.md)

## Accepted slice — provider-reported token usage evidence

- Status: accepted 2026-12-26 under the standing owner approval; implementation CI run [51922601746](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51922601746) on `686d52a` passed (commit-policy, checks, ui and desktop jobs). One independent review failed with one important finding; the fix diff was checked by the coordinating session, not by a second independent review. Fixture evidence only, no live evidence. Part of scope item 2 (token fields of model requests); [ADR 0163](../../../adr/0163-wp10-provider-token-usage-evidence.md).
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
- Open from the review fixes: other effective-clock events can still make `usage-report` refuse a task under an ahead watermark (reproduced with a temporary probe on route A to route B failover; resolved by [ADR 0164](../../../adr/0164-wp10-out-of-order-clock-telemetry.md) below); `usage_unrecorded` is lost when the invocation ends in an error; a transport read failure loses that turn's usage.
- Versions: runner contract 31 to 32, provider contract 5 to 6; telemetry and quota/failover contract versions, schema and event types unchanged.
- Open: a process that dies between the response and the append loses that record; `usage_unrecorded` is not durable; no price snapshot, so cost stays `unknown`. Fixture evidence only; no live call.

## Accepted slice — out-of-order effective-clock telemetry

- Status: accepted 2026-12-26 under the standing owner approval; fixture-backed, two independent review rounds with findings fixed, and implementation CI run [51928678084](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51928678084) on `04fdb00` passed (commit-policy, checks, ui and desktop jobs). Addresses the open [ADR 0163](../../../adr/0163-wp10-provider-token-usage-evidence.md) finding and the removed `docs/mvp-task-list.md` open point. [ADR 0164](../../../adr/0164-wp10-out-of-order-clock-telemetry.md).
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

## Slice — compression-compatibility signal count (beta C6, cross-link)

The runner and telemetry compression-compatibility slice is owned by WP07 ([WP07 records-02 § Slice — Compression compatibility wiring in runner and telemetry (beta C6)](../WP07/records-02.md#slice--compression-compatibility-wiring-in-runner-and-telemetry-beta-c6)): telemetry contract 4 to 5 adds `UsageReport.compression_signals` (a `calculated` count of the active project signals plus the active markers applying to the task), the two signal tables to the shared guard, the `usage-report` human count line and the `trace-usage` fixture assertion; no schema migration, event type, UI or live call. Implemented in `dd79e7e4` with CI run [52621489279](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52621489279) green on all four jobs; accepted with fixture evidence 2026-12-29 under the standing owner approval. Implementation, local results, gate counts and carry-forwards are recorded in the WP07 records file.
