# WP05 · Records 05

[Previous](records-04.md) · [Index](../../WP05-orchestrator.md)

## Slice — ETA history, wait separation and restart suppression (beta C2)

Status: Accepted as **partial** on 2026-12-29 under the standing owner approval for beta C2: implementation `c40118c`, CI run `52587352992` (all four jobs green). Fixture evidence only; Goal ETA history (Q253) stays open.

### Gap analysis (master `b34de65`; storage `crates/impkeeper-storage/src`)

| Item of the row | State before | Evidence | Gap |
|---|---|---|---|
| Goal ETA history (Q253) | missing, blocked | `EtaScope` has only `task`, `attempt` and `slot` (`crates/impkeeper-storage/src/eta.rs:42-46`), and the durable check is `scope IN ('task', 'attempt', 'slot')` (`migrations/0014_eta.sql:28`). No Goal work unit or task-dependency persistence exists: the migrations contain only per-task goal contracts (`migrations/0032_drift_stagnation.sql:5-18`) and no goals or task-dependency table. Q253 requires the longest remaining path over recorded dependencies (`docs/round-18-decisions.md:15`, `:38`); the contract carries it forward "once Goal and dependency persistence exists" (`docs/contracts/eta-contracts.md:67`; `docs/adr/0184-wp05-historical-eta.md:29`). | No Goal ETA can be derived without Goal and dependency persistence. Kept open: an unknown-only Goal scope would be an invented surface. |
| Attempt ETA history | present, not evidenced | `eta_values` is append-only per `(project, task, scope, scope_ref, seq)` with source labels (`migrations/0014_eta.sql:25-42`); rows are appended in `apply_candidate`/`insert_value_row` (`eta.rs:554-589`, `:591-678`), the current attempt is written and prior attempts are recorded `unknown` when an attempt advances (`eta.rs:841-885`). `attempt_eta` returns the latest row (`eta.rs:1118-1147`); `list_eta_history` returns the mixed task rows bounded at 64 oldest first (`eta.rs:1176-1197`). Existing tests cover latest attempt values and handover (`crates/impkeeper-orchestrator/tests/eta_values.rs:957-1042`) but not an ordered attempt history read-back with source labels across reopen. | Fixture proof only: attempt history rows written and read back in order with source labels, persisting across reopen. |
| Slot ETA history | present, not evidenced | Eligible slot rows are appended per trigger in slot order (`eta.rs:750-776`, `:887-906`); `slot_eta` returns the latest row (`eta.rs:1149-1173`); `list_eta_history` includes them (`eta.rs:1176-1197`). Existing tests cover current slot values, child aggregation and settlement (`tests/eta_values.rs:790-954`) but no ordered slot history rows with source labels or reopen. | Fixture proof only: slot history rows written and read back in order with source labels, persisting across reopen. |
| Separate active work from waits | present, quota wait not evidenced | Only `planning`, `running` and `verifying` count as active (`eta_history.rs:36-41`, `:86-88`); wait statuses add no active seconds and paused, stopped and handover segments give no sample (`eta_history.rs:89-106`). Time-budget accounting uses the same active statuses (`eta.rs:310-315`, `:362-371`). Tests cover a generic `waiting` input wait (`tests/eta_historical.rs:207-227`) and pause/api waits for a budget (`tests/eta_values.rs:237-361`), and quota waits store `unknown` with the reset kept separate (`crates/impkeeper-cli/src/orchestrator_fixture.rs:7068-7085`), but no fixture exercises the `waiting_for_quota` status (`quota.rs` transition) in the historical duration or the active-work budget. | Fixture gap: a `waiting_for_quota` wait proves wait time adds no historical duration and no time-budget seconds. |
| Suppress unsupported estimates across restart | present, restart not evidenced | Below `MIN_ETA_HISTORY_SAMPLES = 5` (`eta_history.rs:17`, `:174-177`) or on an unreliable/skewed/pruned timeline (`eta_history.rs:43-45`, `:67-91`, `:109-117`) `apply_history` leaves or resets the candidate to `unknown` (`eta.rs:684-717`); stored rows keep null numeric fields (`eta.rs:554-589`); the read model returns the latest persisted row or synthesized `unknown` (`eta.rs:974-996`, `:998-1017`, `:1109-1116`). Tests cover four versus five samples (`tests/eta_historical.rs:194-204`) and reopening a deadline task (`tests/eta_values.rs:1045-1090`), but no restart fixture asserts a stored `unknown` stays `unknown` after reopen with a paired positive historical control. ADR 0184 keeps a past numeric estimate stored until the next trigger (accepted limit, unchanged). | Fixture gap: reopen keeps an unsupported estimate `unknown` and keeps a supported historical estimate; no production change planned unless the fixture exposes a defect. |

### Objective

Evidence source-labelled ETA history for attempt and slot scopes, separate active work from waits for the `waiting_for_quota` state in historical durations and the active-work time budget, and suppress unsupported estimates across a store restart — with non-vacuous fixture tests and clarified contract text. Keep Goal ETA (Q253) open because Goal and dependency persistence do not exist.

**Scope decision.** The three code behaviours named by the row are already implemented in storage (`eta.rs`, `eta_history.rs`); the proven gaps are the missing non-vacuous fixtures (quota wait, restart suppression with positive control, ordered attempt/slot history read-back) and the contract wording. No production behaviour, API payload, schema or migration change is planned; if a fixture exposes a real defect, the smallest fix within the allowed files is added and recorded.

### Non-goals

Goal ETA aggregation (needs Goal and dependency persistence), UI/display changes, activity-office inspector changes, live provider calls, provider-reported time, ETA-driven reordering or authority, any telemetry/WP10 event change, closing WP05/WP10/Gate C.

### Contracts

[ETA contract](../../../contracts/eta-contracts.md) stays version 2 (`ETA_CONTRACT_VERSION = 2`): no public payload, read-model field, table or schema change. The contract document clarifies that `eta_values` keeps append-only attempt and slot history per `scope_ref` returned by `list_eta_history`, that `waiting_for_quota` adds no active-work seconds or historical sample, that an unsupported recomputation stores and reads `unknown` across reopen (no derivation on read; a past estimate stays until the next trigger per ADR 0184), and moves attempt and slot history out of "Carried forward" while Goal ETA stays carried forward. No orchestrator, telemetry, runner, product API or interface contract change; no new ADR.

### Allowed files

`crates/impkeeper-orchestrator/tests/{eta_historical.rs,eta_values.rs}`; `crates/impkeeper-storage/src/{eta.rs,eta_history.rs}` only if a fixture exposes a proven defect; `docs/contracts/eta-contracts.md` (clarifications only, version 2); `docs/packages/WP05-orchestrator.md`; `docs/packages/evidence/WP05/records-05.md`; `docs/work-plan/beta-dispatch.md` (C2 row); `docs/work-plan/beta-release-ready.md` (`Next implementation` line, under 2 KiB); `docs/mvp-task-list.md` only at acceptance. WP10 brief is untouched because no telemetry changes.

### Acceptance checks

- Non-vacuous fixtures: attempt and slot ETA history rows are written and read back in order with source labels, including attempt 1 and attempt 2 after a retry and after reopening the store; a `waiting_for_quota` wait with a different duration from the samples adds no active duration to completed samples or the current task's historical elapsed time and no time-budget seconds (the active-work-only no-wait baselines are the existing tests `tests/eta_values.rs` `time_budget_counts_active_work_only_and_waits_show_unknown` and `tests/eta_historical.rs` `waits_and_queued_gaps_are_excluded_from_durations_and_elapsed_time`); an estimate with fewer than `MIN_ETA_HISTORY_SAMPLES` samples or an unreliable/pruned timeline is stored and read as `unknown` (null numeric fields) before and after reopening the store on a task whose status does not suppress the value, with a paired positive control where at least five valid completed samples produce and preserve a `historical` value across reopen.
- Existing ETA/storage/orchestrator tests stay green; focused ETA targets, `cargo fmt --all --check`, `git diff --check`, `docs_links`; no contract/schema literal moved so no workspace sweep is required.
- At acceptance: implementation committed, focused gates and remote CI recorded.

### Result and limits

Accepted as partial: implementation `c40118c`, CI run [52587352992](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52587352992) (commit-policy, checks, ui and desktop passed). ETA contract stays version 2, SQLite schema unchanged, no migration, no production behaviour change: the three code behaviours are already implemented in storage and only fixture evidence and contract wording changed.

| Item | Result | Still open |
|---|---|---|
| Attempt and slot ETA history | Evidenced by fixtures: `tests/eta_values.rs` `attempt_and_slot_eta_history_rows_are_ordered_labelled_and_persist` reads back attempt 1 and `slot-a` rows in order with source labels across reopen; `attempt_history_reads_back_in_order_across_a_retry_attempt` reads back attempt 1 and attempt 2 rows in order with source labels after a failed attempt and retry, across reopen. Recording and reading were already implemented. | None for this row. |
| Separate active work from waits | Evidenced by fixtures: `tests/eta_historical.rs` `quota_wait_time_is_excluded_from_historical_duration` (every sample waits 10 000 s in `waiting_for_quota` and the current task waits 20 000 s, so counting the wait changes the result; the 300-second median leaves 200 seconds) and `tests/eta_values.rs` `quota_wait_excludes_wait_time_from_active_work_budget` (`active_seconds = 500`, the wait adds none); the no-wait active-work baselines are the existing `time_budget_counts_active_work_only_and_waits_show_unknown` and `waits_and_queued_gaps_are_excluded_from_durations_and_elapsed_time` tests. | None for this row. |
| Suppress unsupported estimates across restart | Evidenced by the fixture `tests/eta_historical.rs` `unsupported_estimates_stay_unchanged_unknown_across_restart_with_positive_control`: a queued task with four samples (status not suppressed) stays `unknown` across reopen, a pruned timeline on a running task stores and keeps `unknown` across reopen, and the paired positive control preserves a `historical` value across reopen. | Accepted ADR 0184 limit unchanged: a past numeric estimate stays stored until the next approved trigger. |
| Goal ETA history (Q253) | Not built: an unknown-only Goal scope would be an invented surface. | Goal and task-dependency persistence do not exist (`docs/contracts/eta-contracts.md:67`); no later row owns Goal ETA yet (kept under WP05 and Gate C); the C8 evidence review records it open. |

Open: Goal and task-dependency persistence do not exist (`docs/contracts/eta-contracts.md:67`); no later row owns Goal ETA yet (kept under WP05 and Gate C); the C8 evidence review records it open.

### Review and gates

- Independent review: `approve` with findings F1–F7, all applied in `c40118c`: F1 the Goal ETA carry-forward records that no later row owns it (kept under WP05 and Gate C); F2 the WP05 hub drops attempt and slot history from the open remainder; F3 the quota-wait fixture gives the current task a different wait duration (20 000 s against the samples' 10 000 s) so symmetric wait counting changes the result; F4 the below-minimum reopen leg reads a queued task (not suppressed by status) instead of a cancelled one, and only non-vacuous legs are cited; F5 a retry fixture records attempt 1 and attempt 2 and proves ordered read-back across `scope_ref` values with source labels across reopen; F6 the acceptance checks cite the pre-existing no-wait active-work baselines instead of claiming the new fixtures prove them; F7 `eta-contracts.md` drops the redundant "and queued time".
- Local gates: `cargo fmt --all --check` clean; `git diff --check` clean; `cargo test --locked -p impkeeper-orchestrator --test eta_historical --test eta_values --test eta_ui_golden`: `eta_historical` 11 passed, `eta_ui_golden` 1 passed, `eta_values` 21 passed, 0 failed; `cargo clippy --locked -p impkeeper-orchestrator --all-targets -- -D warnings` clean; `cargo test --locked -p impkeeper-core --test docs_links` 1 passed (rerun after this acceptance edit); `scripts/check-commits.sh origin/master..HEAD` 2 commits checked before the implementation push and 3 before the acceptance push. No contract/schema constant moved, so no workspace sweep.
- Remote CI: [run 52587352992](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52587352992) on `c40118c` passed commit-policy, checks, ui and desktop. Accepted as partial under the standing owner approval; fixture evidence only, WP05 and Gate C remain open.

### Budget

One implementation session (cap 4 agent-hours); fixtures only, no live provider calls, no paid services.

### Open / carried forward

| Item | Plan |
|---|---|
| Goal ETA history (Q253) | Still open: Goal and task-dependency persistence do not exist (`docs/contracts/eta-contracts.md:67`); no later row owns Goal ETA yet (kept under WP05 and Gate C); the C8 evidence review records it open. |
| Attempt and slot history | Evidenced by fixtures in this slice; recording and reading were already implemented. |
| Active work versus waits | Evidenced by a `waiting_for_quota` fixture in this slice; no production change expected. |
| Restart suppression | Evidenced by a reopen fixture with positive control; accepted ADR 0184 limit (a past estimate stays until the next trigger) remains unchanged. |
| WP10 telemetry | No telemetry change; WP10 documentation untouched. |
