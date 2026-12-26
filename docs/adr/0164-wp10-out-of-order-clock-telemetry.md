# ADR 0164 — WP10 out-of-order effective-clock telemetry stays readable

- Status: accepted 2026-12-26 under the standing owner approval with local fixture evidence, two independent review rounds (findings fixed) and passing implementation CI run [51928678084](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51928678084) on `04fdb00` ([result](../packages/WP10-telemetry-analytics.md#accepted-slice--out-of-order-effective-clock-telemetry)).
- Decision scope: the WP10 telemetry readers (`impkeeper-storage::task_telemetry`, the CLI read commands and the orchestrator wrappers). No migration, event type, writer clock, route, dependency or contract-version change. Amends the reader strictness recorded in [ADR 0163](0163-wp10-provider-token-usage-evidence.md) and the failover clock wording of [ADR 0047](0047-wp06-health-clock-gates.md) and the [quota/failover contract](../contracts/quota-failover-contracts.md), and the timestamp wording of the [telemetry contract](../contracts/telemetry-contracts.md).

## Context

Two clocks write task telemetry. The forward-only effective clock (`max(raw clock, clock_watermark)`, ADR 0047) stamps the quota-wait, failover decision, failover application (handover attempt, task handover, context rotation and status events), resume and health/breaker writes. The raw injected clock stamps the other events, including the runner's usage evidence after ADR 0163. When the watermark is ahead of the wall clock, an effective-clock event is stored between two raw-clock events with a later `created_at` than the next event's.

`load_events` rejected any decreasing event timestamp with `telemetry_payload`, so `usage-report`, `--trace` and export refused such a task permanently. A route A to route B failover with the watermark 5 s ahead reproduces it. The same clock mix also closes a handover attempt on the raw clock before its effective-clock `created_at` (`load_attempts` refused it) and can close a status interval before it opened (`build_transitions` and the waiting-time derivation refused it).

## Writers using the effective clock (inventory)

- `Database::wait_for_quota` (`quota.rs`) via `write_wait_tx`: task update, `task_status_changed` event, task handover attempt and ETA events; the wait-time rule also validates against the effective time.
- `Database::apply_failover` / `apply_failover_fenced` (`failover.rs`): decision row and event, wait or handover transition (`task_status_changed`, `task_handover_recorded`, `context_rotated`, new attempt and handover rows), ETA events; the lease-expiry and wait validation use the effective time.
- `Database::record_failover_decision` (`quota.rs`): failover decision row `recorded_at` and `failover_decision_recorded` event.
- `Database::resume_task` (`orchestrator.rs`): `task_status_changed` resumed event, task update and ETA events; the `quota_wait_not_due` guard uses the effective time.
- Health, breaker and gate writes that record no task event (`health.rs`: persistent faults, active-health config/probe; `quota.rs`: `breaker_state`, `record_breaker_failure`, `record_breaker_success`; orchestrator `gate_now` in admission, provider-failure handling and quota-wait resume).

## Readers that assumed monotonic timestamps (inventory)

- `task_telemetry::load_events`: rejected a decreasing event `created_at`.
- `task_telemetry::build_transitions`: rejected a `task_status_changed` event older than the previous transition.
- `task_telemetry::build_report`: rejected a waiting interval closed before it opened.
- `task_telemetry::load_attempts`: rejected `ended_at < created_at`.
- `task_telemetry::prune_task_telemetry_events` and the `telemetry-prune` CLI: refuse a non-prefix cutoff (`telemetry_prune_refused`) when a lower sequence is not older than the bound.
- Order-insensitive or seq-based readers that stay correct: `elapsed_seconds` minimum/maximum span, trace sorting by `(recorded_at, source rank, tie)`, `attempt_for_time`/`session_for_time` maxima, `phase_for_event` by event `seq` and `phase_for_time` by the highest-sequence transition at or before the timestamp, and effort rows sorted by `(recorded_at, source_rank, seq)`.

## Decision

- Keep every writer on its current clock. The effective clock stays the gate clock for quota windows, quota waits, breakers, persistent faults, lease expiry and emergency-stop checks; a backward wall-clock jump must not reopen an expired breaker, release a not-due wait or weaken an emergency-stop gate.
- Make the telemetry readers tolerant of the clock mix instead:
  - Events are ordered by `seq`; a stored `created_at` may decrease between consecutive event rows. Sequence positivity and non-negative timestamps stay fail-closed.
  - The status timeline follows event `seq`; each transition gets a monotonic effective timestamp (the running maximum of transition `created_at` values up to that sequence) and the final interval closes at the latest recorded timestamp. Intervals therefore never overlap, a transition stamped below the running maximum closes zero seconds, and total waiting never exceeds elapsed.
  - A `task_attempts` row may carry `ended_at < created_at` (the handover attempt opens on the effective clock and closes on the raw clock); negative timestamps stay fail-closed.
  - Attempt and session correlation keep their existing timestamp rule (`created_at ≤ recorded_at` / `recorded_at ≤ recorded_at`). An entry stored before an ahead-stamped handover attempt or handover row therefore correlates to the earlier attempt or session; this is a documented limitation, not rewritten on read.
- Keep every other validation fail-closed: malformed payloads, malformed statuses or reasons, invalid attempt modes, step kinds, observation labels or effort tokens, negative timestamps, negative/zero sequences, delegation `finished_at < started_at` (delegation writers use only the raw clock), and the prune non-prefix boundary refusal all still fail with their existing labels.

## Consequences

- Already stored out-of-order rows and new rows written while the watermark is ahead are readable through `usage-report`, trace, export, storage APIs and the CLI.
- New streams can still be non-monotonic during watermark-ahead periods; the contract documents that ordering is by `seq`, that the status timeline uses the running maximum timestamp (so total waiting never exceeds elapsed), that these effective timestamps drive waiting time only while trace phase lookup keeps the recorded transition timestamps, and that attempt/session correlation uses the raw timestamp rule and can attribute an entry before an ahead handover attempt or handover row to the earlier attempt/session.
- `telemetry-prune` can refuse an ambiguous non-prefix boundary created by such rows; the operator must wait until the boundary is a prefix or prune explicitly with a safe `--before`. No automatic deletion exists and none is added.
- No schema, event type, contract-version or UI change; the telemetry and quota/failover contract wording is amended in place.

## Rejected alternatives

- Changing all effective-clock writers to stamp raw event timestamps: it still needs tolerant readers for already stored rows, and it splits single gate transactions (wait validation, lease expiry, wait transition) across two clocks, widening the change across gate code, contracts and existing effective-clock tests for no gate-safety gain.
- Dropping or resetting the clock watermark: it weakens the quota-window, wait, breaker and emergency-stop gates against a backward wall-clock jump.
- Rewriting or clamping stored timestamps on read: it invents timestamps that were never recorded and hides the clock mix from the trace.
- Special-casing only failover-decision events: future or existing effective-clock writers (wait, handover, resume, quota wait) would reintroduce the refusal.
