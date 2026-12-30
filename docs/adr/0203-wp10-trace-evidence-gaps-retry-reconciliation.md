# ADR 0203 — WP10 trace evidence gaps and retry reconciliation over retained rows

- Status: proposed 2026-12-30 for beta D4 (WP10); fixture evidence recorded in [WP10 records 03](../packages/evidence/WP10/records-03.md#slice-proposal--d4-trace-wp0309-evidence-missing-evidence-and-retry-reconciliation); telemetry contract 6
- Decision scope: WP10 beta D4; telemetry contract 5 to 6. No migration (schema 50 unchanged), no event type, no writer change, no UI or product API change.
- Related: [telemetry contracts](../contracts/telemetry-contracts.md), [WP10 brief](../packages/WP10-telemetry-analytics.md), [beta routing](../work-plan/beta-routing.md), [ADR 0164](0164-wp10-out-of-order-clock-telemetry.md), [ADR 0187](0187-wp10-project-analytics-read-model.md)

## Context

Beta D4 asks that WP03–09 be traceable from request to effect to recovery, that missing evidence be flagged, that retries be reconciled and that measured, estimated and unknown usage stay separate. The accepted telemetry contract 5 already derives a linked task trace over events, attempts, delegations, cache observations and step outcomes and a labelled usage report with per-label token and cost totals, but it does not say where evidence is expected and absent: an unclosed attempt, an attempt without any step outcome, a started effect without a recorded result, a handover attempt without its handover record (or the reverse) and a task without a terminal outcome all look like ordinary zeros. Retries are counted only as `task_attempts` rows with mode `retry`, handover attempts are not visible and no invariant prevents a retry from being counted twice across attempt, handover and restart.

## Decision

- Keep every new value derived on request in the existing read path from retained rows; add `UsageReport.missing_evidence` (fixed-order rows `attempt_without_close`, `attempt_without_step_outcome`, `effect_without_result`, `handover_attempt_without_record`, `handover_record_without_attempt`, `task_without_terminal_outcome`, each a `flag` and a `calculated` count) and `UsageReport.retry_reconciliation` (the attempt-mode partition plus the separate per-boundary signals `handover_records`, `failover_decisions`, `failure_outcomes`, `restart_recoveries` and `retrying_transitions`).
- Count effects at count level: started effects are `max(effect_prepared, effect_dispatched)` and results are `effect_confirmed + effect_rejected + effect_uncertain + effect_reconciled + effect_compensated`, saturating at zero. Do not read the journal table into the report.
- Enforce the retry partition fail-closed in core validation: `attempts = initial_attempts + retry_attempts + restart_attempts + handover_attempts` and agreement with `UsageReport.attempts`, `.retries` and `.restarts`; boundary signals stay separate counts and are never added into the retry count.
- Keep counts over retained rows only; a `0` flag means no matching retained row, not a claim about pruned or unrecorded activity. Add no schema, event type, writer change or new stream.

## Consequences

- Missing evidence becomes visible without changing what the runtime records; a task-scoped provider-turn-without-token-evidence flag stays open because the retained ledger stores no task-scoped provider-turn or request row.
- Effect reconciliation is count-level, not per-effect identity, until a report reads a task-scoped effect identity join.
- Retention pruning can lower a flag to zero without reconstructing the absent row; the report stays honest because flags share the report's retained-row scope.
- Existing reports from contract 6 carry two additional keys in JSON, export and human output; consumers of contract 5 must bump.

## Alternatives rejected

- A new evidence-gap event stream or table: a second copy of retained facts with its own retention, consistency and redaction rules.
- Turning absent evidence into `unknown` labels inside the existing counts: `unknown` already means "value not recorded" for a present record and would hide which row was expected and missing.
- Counting retries by summing attempt, handover and failover signals: double counts one recovery across boundaries and cannot stay fail-closed under one partition invariant.
