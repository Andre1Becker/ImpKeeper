# ADR 0204 — WP10 Model Performance Registry as a derived read model

- Status: proposed 2026-12-30 for beta D5 (WP10); fixture evidence recorded in [WP10 records 04](../packages/evidence/WP10/records-04.md#slice-proposal--d5-workload-class-performance-records-model-performance-registry); telemetry contract 7
- Decision scope: WP10 beta D5; telemetry contract 6 to 7. No migration (schema 50 unchanged), no event type, no writer change, no UI or product API change.
- Related: [telemetry contracts](../contracts/telemetry-contracts.md), [WP10 brief](../packages/WP10-telemetry-analytics.md), [beta routing](../work-plan/beta-routing.md), [ADR 0086](0086-adaptive-intelligence-boundary.md), [ADR 0187](0187-wp10-project-analytics-read-model.md), [round 7 Q97/Q101](../round-7-decisions.md), [round 22 Q271/Q282](../round-22-decisions.md)

## Context

Beta D5 asks WP10 to build workload-class performance records with sample sizes, outcome, cost, retries and confidence, check sparse data and calibrate against held-out outcomes. [ADR 0086](0086-adaptive-intelligence-boundary.md) makes the Model Performance Registry a WP10 data product read by WP11, and no component may both select at runtime and persist a configuration change. Today WP10 derives a trace, a usage report and a project analytics read model over retained rows, but no record groups task outcomes by comparable workload, no evidence class distinguishes sparse from established data, and no calibration compares an estimate against observed outcomes.

The retained ledger records no task category, complexity or design/verification label (Q97 list), so a workload class cannot be read from a task column. What stored rows do carry is the workflow template a task runs (`extension_workflow_runs`, already the task's work type for historical ETA) and the route context of the latest route-selection explanation or failover decision (`selected_provider`, `selected_model`, `selected_effort`, `route_mode`). A pre-execution cost or success estimate is not stored; ETA agent hints are the only recorded estimate and are scoped to remaining seconds.

## Decision

- Derive the registry on request as a project-scoped, read-only projection over retained rows (no table, no migration, no writer). Storage validates the request (`telemetry_registry`), runs the shared telemetry schema guard and loads the project's tasks in one read-only snapshot, failing closed with `telemetry_payload` on any malformed row before emitting anything.
- Group records by `(workload_class, template_version, provider, model, effort, route_mode)` from recorded metadata only: `workload_class` is `general`, or `workflow:<extension_id>` when the task has an `extension_workflow_runs` row with `template_version` from that row; the route fields come from the latest recorded route row (`route_selection_explanations` before `failover_decisions` on equal timestamps) and stay `unknown`/`null` when none is recorded.
- Record per group: `samples` (terminal outcomes by `captured_at`), `successes`, `partial_results` (completed after at least one retry, restart or handover attempt), `failures`, `cancelled`, `in_progress`, `attempts`, `retries`, `elapsed_seconds`, `cost` (usage-report bucket and label-record shape), `success_rate_percent`, `uncertainty` and `evidence_class`. Bounded list: `MAX_PERFORMANCE_REGISTRY_RECORDS = 64` in ascending key order with `truncated` when groups were dropped.
- Evidence classes are distinct and derived fail-closed from the record at `captured_at`: `unknown` (0 samples), `stale` (latest terminal outcome older than `MAX_PERFORMANCE_STALE_AGE_SECONDS = 2_592_000` before `captured_at`), otherwise `preliminary` (1–4), `developing` (5–19) or `established` (20 or more samples). A record below the minimum evidence sample count never reports a fabricated score or interval; `unknown` carries `null`.
- Uncertainty is the Wilson 95% score interval (`z = 1.96`) computed in checked integer arithmetic from `successes` and `samples`, reported as whole-percent `success_rate_lower_percent` and `success_rate_upper_percent`. It brackets the observed success rate and is `unknown` together with the rate when `samples = 0`.
- Calibration is reported per `workload_class` against a held-out outcome split: the request carries `held_out_start`; estimation rows are terminal outcomes before it, held-out rows are terminal outcomes in `[held_out_start, captured_at]`. `estimated_success_percent` needs at least `MIN_PERFORMANCE_EVIDENCE_SAMPLES = 5` estimation samples (else `unknown`), `observed_success_percent` needs at least one held-out terminal outcome, `error_percent_points` is their absolute difference and `status` is `calibrated` at or below `CALIBRATION_TOLERANCE_PERCENT_POINTS = 10`, `miscalibrated` above it, or `unknown`. Calibration is informational: no field in the registry gates a decision on confidence.
- Expose read-only wrappers `Database::performance_registry` and `Orchestrator::performance_registry`, the read-only CLI `impkeeper performance-registry` and a CI-registered `performance-registry` fixture scenario. No prompt, goal, output, note or reasoning content is read or emitted.

## Consequences

- The registry needs no schema, migration, event, writer or retention rule of its own; it disappears with the rows it reads like the analytics read model. Cost grows with the retained rows of the project; there is no paging.
- Workload classes are coarse until a task category or complexity field is recorded (Q97 categories, `unknown` today): `general` groups all non-workflow traces and `workflow:<extension_id>` groups template runs. Finer classes and route attribution stay carried forward.
- Calibration compares the estimation partition's observed success rate against the held-out observed success rate, not a model-reported pre-execution estimate, because no per-task cost/success estimate is stored yet (Q282 recording stays carried forward). It still detects a deliberately skewed split and refuses a prediction below the sample threshold.
- Uncalibrated or sparse evidence is visible as `unknown`/`preliminary` and an interval, never as a gate; WP11 (D9–D11) must treat the registry as advisory history.
- No component selects and persists: the registry writes nothing, so the ADR 0086 boundary holds until WP11 consumes it read-only.

## Alternatives rejected

- A durable registry projection table: a second copy of retained facts with its own migration, retention, deletion and consistency rules, while every input is already stored.
- A universal model or provider leaderboard: Q97 asks for comparable workload profiles; per workload-class and route records avoid a leaderboard.
- Trusting the observed success rate alone: sparse samples would read as precise; the sample threshold, evidence classes and Wilson interval keep sparse data labelled and uncertain.
- Treating the calibration status as a routing gate: Q282 and ADR 0086 forbid uncalibrated confidence acting as a gate.
