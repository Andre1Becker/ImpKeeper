# Telemetry contracts

| Field | Value |
|---|---|
| Telemetry contract | `TELEMETRY_CONTRACT_VERSION = 1` |
| Event schema | `EVENT_SCHEMA_VERSION = 1` |
| SQLite schema | `DB_SCHEMA_VERSION = 34` (unchanged; no migration) |
| Owner | [WP10 Telemetry and analytics](../packages/WP10-telemetry-analytics.md) |
| Latest change | Version 1, 2026-12-24, [ADR 0135](../adr/0135-wp10-task-trace-usage.md): fixture-backed minimal task trace, labelled usage report and redacted export over the existing event ledger and boundary telemetry |
| History and evidence | [Version changelog](changelog/telemetry-contracts.md), [WP10 slice evidence](../packages/evidence/WP10-telemetry-analytics-slices.md) |
| Document format | [ADR 0116](../adr/0116-contract-document-format.md) |

## Scope

This contract defines the derived, fixture-backed read models over the existing event ledger and boundary telemetry of WP10 scope item 1: one linked task trace, one usage report and one redacted export. It adds no SQLite schema, migration, event type, backend write path, UI or live read-model server; all data is derived from rows recorded by the existing WP05, WP06, WP07 and WP09 slices and every scenario is fixture-only.

- The contract covers the record shapes, correlation IDs, the five-label vocabulary and its per-value rules, pricing snapshot and cost rules, aggregation and comparison definitions, export format, retention and deletion semantics, redaction rules and the fixture scenario (WP10 scope item 1, [Round 10](../round-10-decisions.md) Q190, [work plan](../work-plan/telemetry.md)).
- The read path is a pure projection: `synapbench-storage::task_telemetry` reads the retained rows of one project and task and writes nothing — no event, row, audit entry, schema change, lease, approval, grant, budget or authority change. `synapbench-orchestrator::telemetry` exposes read-only wrappers with the same guarantees. No call invokes a provider, model, worker, network, credential or paid route.
- Version constants unchanged: `DB_SCHEMA_VERSION = 34`, `EVENT_SCHEMA_VERSION = 1`, `PRODUCT_API_CONTRACT_VERSION = 12`, `API_SCHEMA_VERSION = 1`, `CURSOR_VERSION = 1`, `PROVIDER_CONTRACT_VERSION = 4`, `QUOTA_FAILOVER_CONTRACT_VERSION = 7`, `ORCHESTRATOR_CONTRACT_VERSION = 37`, `RUNNER_CONTRACT_VERSION = 20`, `UI_CONTRACT_VERSION = 31`.
- Out of scope in v1: the CLI `usage-report`/`trace` read and export command group, bounded retention/deletion commands, instrumentation across WP03–09, Model Performance Registry, analytics aggregation/filters/comparison, analytics UI (WP13), price tables and live provider evidence.

## Labels and value rules

Every value carries one of the five `TelemetryLabel` values from `synapbench-core::quota`: `measured`, `provider_reported`, `calculated`, `estimated` or `unknown`.

| Label | Meaning in this contract |
|---|---|
| `measured` | A recorded fact of the local system: a trace entry (timestamp, recorded event, attempt span, subagent span), the latest recorded selected effort, or a terminal task outcome recorded in the status timeline. |
| `provider_reported` | A token, cache or cost value reported by the provider in a stored evidence record or cache observation. |
| `calculated` | A value derived by this contract from recorded rows: elapsed and waiting seconds, counts over recorded rows, per-label sums, the weighted cache hit rate and the aggregate and parallel subagent seconds. |
| `estimated` | A token, cache or cost value recorded as an estimate by the host. |
| `unknown` | A value the retained ledger does not record. It carries `null` and is never rendered as `0` and never replaced by an estimate. |

- `LabelledCount` has the exact keys `label` and `value` (`u64` or `null`); `LabelledText` has the exact keys `label` and `value` (bounded token of 1–128 characters of `[A-Za-z0-9_.:-]` or `null`). Invariant: `label = unknown` exactly when `value = null`; any other label requires a value. `measured`, `provider_reported`, `calculated`, `estimated` and `unknown` values never merge into one another.
- Token totals stay per label with fixed label order `measured`, `provider_reported`, `calculated`, `estimated`, `unknown`. A category sum is `null` when no row of that label carries the category; `unknown` evidence rows count as records and carry no category value (their sums stay `null`). A token category recorded as `0` stays `0`. Report validation enforces `cache_read ≤ input` and `reasoning ≤ output` per label row and `uncached = input - cache_read` whenever the input, cache-read and uncached sums are all present.
- Counts over recorded rows are `calculated`; `0` means no matching retained row is recorded and is never a claim about pruned or unrecorded activity.
- Recorded rows are revalidated fail-closed before aggregation: token bounds and consistency (`cache_read ≤ input`, `reasoning ≤ output`, derived `uncached = input - cache_read`), pricing version, currency, rate and cost bounds, cost-label rules, note bounds, attempt mode, step outcome kind, task status and wait reason values, event seq positivity and non-decreasing event timestamps, effort row seq, timestamp and effort token. Every required row field and every stored cost evidence payload is validated before any accumulation or checked sum, so a malformed, missing or inconsistent stored row fails `telemetry_payload` ahead of `telemetry_overflow` and without a partial result.

## Record shapes

### Task trace

`TaskTrace` exact keys: `contract_version` (`1`), `project_id`, `task_id`, `limit` (`1..=256`), `truncated` (boolean) and `entries`.

`TaskTraceEntry` exact keys:

| Key | Rule |
|---|---|
| `ordinal` | `1..=n` in trace order; consecutive and unique. |
| `source` | One of `event`, `attempt`, `delegation`, `cache_observation`, `step_outcome` (fixed order for tie-breaking). |
| `source_ref` | Bounded token (`1..=MAX_TELEMETRY_SOURCE_REF_CHARS = 146` characters of `[A-Za-z0-9_.:-]`; the bound covers `subagent:<slot>:finished` over the maximum delegation slot of `MAX_TELEMETRY_DELEGATION_SLOT_CHARS = 128` characters), unique in the trace, with grammar fixed by source and kind: `event:<seq>` for `event`, `attempt:<n>:opened`/`:closed` for `attempt`, `subagent:<slot>:started`/`:finished` for `delegation`, `cache:<observation_seq>` for `cache_observation`, `step:<attempt>:<seq>` for `step_outcome`. Sequence and attempt segments are canonical positive decimal integers (no leading zero, no sign). |
| `kind` | Fixed vocabulary of the source: the `EventType` string for `event`; `attempt_opened` or `attempt_closed`; `subagent_started` or `subagent_finished`; `cache_observation`; one of the eight `StepKind` strings (`failure`, `tool_call`, `rewrite`, `read`, `delegation`, `narration`, `compression`, `spend`) for `step_outcome`. |
| `label` | `measured` for `event`, `attempt`, `delegation` and `step_outcome`; `provider_reported` or `estimated` from the stored observation for `cache_observation`. `calculated` and `unknown` are refused on trace entries. |
| `recorded_at` | Non-negative unix second recorded on the row. |
| `state_version` | The event `state_version` on `event` entries; `null` on every other source. |
| `correlation` | Exact keys `project_id`, `task_id`, `attempt`, `session`, `phase`, `request`, `tool`, `subagent`, `workflow`. |

`TraceCorrelation` rules:

- `project_id` and `task_id` equal the trace's ids.
- `phase` is one of the fixed labels `queue`, `planning`, `execution`, `verification`, `waiting`, `recovery`, `stopped`, `terminal`, derived from the task status in effect at `recorded_at`: `draft`/`queued` → `queue`, `planning` → `planning`, `running` → `execution`, `verifying` → `verification`, `waiting`/`waiting_for_approval`/`waiting_for_quota`/`paused`/`blocked`/`retrying` → `waiting`, `reconciling` → `recovery`, `stopped` → `stopped`, `completed`/`failed`/`cancelled` → `terminal`. A `task_created` event is in `queue`; a `task_status_changed` event is in the phase of its `to` status; with no preceding status event the phase is `queue`.
- `attempt` is the attempt number active at `recorded_at` (the latest `task_attempts` row with `created_at ≤ recorded_at`), the own number on an attempt entry, the slot's attempt on a delegation entry, and `null` when no attempt is recorded at or before `recorded_at`. Core validation requires the attempt number on `attempt` and `step_outcome` entries to equal the attempt segment of `source_ref`, requires a non-null attempt on `delegation` entries and refuses `0`.
- `session` is the latest `task_handovers.target_session` with `recorded_at ≤ entry.recorded_at`; `null` before the first handover because the initial session is not recorded in the ledger.
- `subagent` is the delegation slot on delegation entries and `null` otherwise; core validation refuses a non-null `subagent` on any other source and requires it to equal the slot in the delegation `source_ref`.
- `tool` is the bounded step fingerprint on `step_outcome` entries of kind `tool_call` and `null` otherwise; core validation refuses a non-null `tool` on any other entry and requires a non-null `tool` on every `tool_call` step outcome.
- `request` and `workflow` are always `null` in v1: no request or workflow correlation id is stored task-scoped in the retained ledger. A non-null value fails `telemetry_trace` (and `telemetry_payload` through storage).

Trace sources and ordering:

- `event`: every retained `events` row of the task (`kind` = event type, `label` = `measured`, `state_version` = row value).
- `attempt`: `task_attempts` rows, opened at `created_at` and closed at `ended_at` when present.
- `delegation`: `task_delegations` rows, started at `started_at` and finished at `finished_at` when present; `correlation.attempt` is the slot attempt.
- `cache_observation`: `context_cache_observations` rows; `label` is the stored `provider_reported` or `estimated` measurement label.
- `step_outcome`: `step_outcomes` rows; `kind` is the stored step kind and `correlation.tool` carries the fingerprint for `tool_call`.
- Order key `(recorded_at ascending, source rank event < attempt < delegation < cache_observation < step_outcome)`; equal timestamps within one source keep their recorded sequence (event seq ascending; attempt number ascending with opened before closed; delegation started entries before finished entries, then slot order; observation seq ascending; step outcome seq ascending). Core validation enforces this within-source order for every equal-timestamp run. `limit` truncates the ordered list to its first `limit` entries and sets `truncated` when further entries exist. The usage report is never affected by the trace limit.

### Usage report

`UsageReport` exact keys: `contract_version` (`1`), `project_id`, `task_id`, `elapsed_seconds`, `waiting_seconds`, `waiting_by_reason`, `token_totals`, `cache_observations`, `cache_hit_rate_percent`, `requested_effort`, `effective_effort`, `cost`, `task_outcome`, `attempts`, `retries`, `restarts`, `tool_calls`, `errors`, `timeouts`, `compressions`, `checkpoints`, `rotations`, `failovers`, `confirmed_effects`, `rejected_effects`, `uncertain_effects`, `subagent_spans`, `subagent_open`, `subagent_aggregate_seconds`, `subagent_parallel_seconds`.

| Field | Shape and derivation |
|---|---|
| `elapsed_seconds` | `LabelledCount`, `calculated`: latest minus earliest recorded timestamp across the task's retained events, attempts (`created_at`, `ended_at`), delegation slots (`started_at`, `finished_at`), handovers (`recorded_at`), cache observations and step outcomes; `unknown` when no timestamp is retained. |
| `waiting_seconds` | `LabelledCount`, `calculated`: total duration of the waiting-status intervals of the status timeline; `unknown` when the retained timeline does not start at the task's `task_created` event (for example after the first event was pruned). |
| `waiting_by_reason` | Array in fixed reason order `input`, `approval`, `credential`, `quota`, `budget`, `dependency`, `resource`, `retry`, `paused`, `blocked`; each row has exact keys `reason` and `seconds` (`LabelledCount`, `calculated` or `unknown` together with `waiting_seconds`). |
| `token_totals` | Array of 5 rows in fixed label order; each row has exact keys `label`, `records`, `input_tokens`, `output_tokens`, `reasoning_tokens`, `cache_read_tokens`, `cache_write_tokens`, `uncached_tokens`. Sums come from strictly revalidated `cost_evidence_recorded` payloads; `records` counts rows with that token label; sums stay `null` without a contributing value. |
| `cache_observations` | Array of 2 rows in fixed order `provider_reported`, `estimated`; exact keys `label`, `records`, `cache_read_tokens`, `cache_write_tokens`, `uncached_input_tokens`, `estimated_input_tokens`. Sums are `calculated` from the task's `context_cache_observations` rows of that label; fields of the other label stay `null`. |
| `cache_hit_rate_percent` | `LabelledCount`, `calculated`: `floor(sum(cache_read) * 100 / (sum(cache_read) + sum(uncached_input)))` over the task's `provider_reported` cache observations; `unknown` without a `provider_reported` observation or with a zero denominator; estimated observations never contribute. Report validation recomputes the value from the provider-reported cache row and refuses a mismatch, a calculated value with a zero denominator or an `unknown` value while the denominator is non-zero. |
| `requested_effort` | `LabelledText`, `unknown` in v1: no requested-effort field is stored in the retained ledger. |
| `effective_effort` | `LabelledText`, `measured`: the latest non-null `selected_effort` across the task's `route_selection_explanations` and `failover_decisions` rows ordered by `recorded_at` ascending, route explanations before failover decisions on ties, then sequence; `unknown` when none is recorded. |
| `cost` | Exact keys `buckets` and `records_by_label`. `buckets` rows have exact keys `currency`, `pricing_snapshot_version`, `label`, `records`, `cost_micros`, one bucket per `(currency, pricing_snapshot_version, cost label)` for known cost labels `measured`, `provider_reported`, `calculated`, `estimated`, sorted by currency, then pricing snapshot version, then label order; at most `MAX_TELEMETRY_COST_BUCKETS = 1024` buckets. A bucket sum may exceed the per-record `MAX_TELEMETRY_COST_MICROS` write bound: bucket sums are checked additions and overflow fails `telemetry_overflow`, not `telemetry_payload`. `records_by_label` has 5 rows in fixed label order with exact keys `label`, `records` covering every cost label including `unknown`; `unknown` cost rows produce no bucket. |
| `task_outcome` | `LabelledText`, `measured` with `completed`, `failed` or `cancelled` when the status timeline's latest status is terminal; `unknown` otherwise. |
| `attempts`, `retries`, `restarts` | `LabelledCount`, `calculated`: `task_attempts` rows of the task; rows with mode `retry`; rows with mode `restart`. Mode values are `initial`, `retry`, `restart`, `handover`. |
| `tool_calls`, `errors`, `compressions` | `LabelledCount`, `calculated`: `step_outcomes` rows of the task with kind `tool_call`, `failure`, `compression`. |
| `timeouts` | `LabelledCount`, `calculated`: `extension_worker_runs` rows of the project with `scope_kind = 'task'`, `scope_id = task_id` and `outcome = 'timeout'`. Project- and other-scope worker timeouts are not attributable to the task and are excluded. |
| `checkpoints`, `rotations`, `failovers`, `confirmed_effects`, `rejected_effects`, `uncertain_effects` | `LabelledCount`, `calculated`: retained events of type `checkpoint_saved`, `context_rotated`, `failover_decision_recorded`, `effect_confirmed`, `effect_rejected`, `effect_uncertain`. |
| `subagent_spans`, `subagent_open` | `LabelledCount`, `calculated`: `task_delegations` rows of the task; rows still in state `started`. |
| `subagent_aggregate_seconds` | `LabelledCount`, `calculated`: sum of `finished_at - started_at` over finished slots (states `verified`, `required_failed`, `optional_failed` with `finished_at` present); `unknown` when no slot is finished. Report validation requires `subagent_aggregate_seconds` and `subagent_parallel_seconds` to carry the same known/unknown label and requires both `unknown` when `subagent_spans` is `0`. |
| `subagent_parallel_seconds` | `LabelledCount`, `calculated`: union length of the finished slot intervals; `unknown` when no slot is finished; shares its known/unknown label with `subagent_aggregate_seconds`. |

### Aggregation definitions

- **Status timeline:** starts at the `task_created` event with status `queued` at its `created_at`; each `task_status_changed` event closes the current interval at its `created_at` (a negative duration fails `telemetry_payload`) and opens the next status from the event's `to` status. `to` must parse as a `TaskStatus`; a `waiting` event's `reason` must parse as a `WaitReason`; any other payload reason is an optional string. The open final interval closes at the latest recorded timestamp of the task.
- **Waiting reasoning:** `waiting` uses its `WaitReason` string (`input`, `approval`, `credential`, `quota`, `budget`, `dependency`, `resource`); `waiting_for_approval` → `approval`; `waiting_for_quota` → `quota`; `paused` → `paused`; `blocked` → `blocked`; `retrying` → `retry`. Every other status accrues no waiting time.
- **Queue vs waiting:** `queued` is queue time and does not count as waiting.
- **Comparison:** values are comparable only within the same label and, for cost, within the same currency and pricing snapshot version; `unknown` values are never compared as zero and never counted as success or failure.
- **Checked arithmetic:** every sum uses checked addition; overflow or more than `MAX_TELEMETRY_COST_BUCKETS` buckets fails `telemetry_overflow` and returns no partial report.

### Export

`TelemetryExport` exact keys: `contract_version` (`1`), `export_format` (`json`), `project_id`, `task_id`, `trace`, `usage_report`.

- Format: one compact single-line UTF-8 JSON object in declaration key order (`serde_json::to_string`, no trailing newline), containing only the keys above. `trace`, `usage_report` and every nested record carry exactly their documented keys; the ids and the trace's `project_id`/`task_id` must equal the export ids and every trace correlation id must match. Any extra, missing or inconsistent key fails `telemetry_export` (storage: `telemetry_payload`).
- No prompt, raw output, event payload body, message text, reasoning content, reasoning summary, tool argument or raw tool output exists anywhere in the export; the export carries metadata, counts, labels, bounded tokens, currency and pricing snapshot version only.

## Validation order, bounds and fixed labels

Read path (`task_trace`, `task_usage_report`, `export_task_telemetry`), fixed order:

1. `telemetry_identity`: `project_id` and `task_id` are identity tokens of 1–128 characters of `[A-Za-z0-9_.:-]`.
2. `telemetry_limit`: trace/export `limit` outside `1..=256`.
3. `telemetry_schema`: a required table or column is missing (the read fails closed instead of returning partial data).
4. Task load: `task_not_found` or `project_mismatch`.
5. `telemetry_payload`: malformed, missing or inconsistent stored row or payload, malformed status timeline, invalid attempt mode, step kind or observation row, decreasing timestamps, or a produced trace, report or export that fails its core validation.
6. `telemetry_overflow`: checked sum or bucket bound exceeded.
7. `telemetry_redaction`: export only — the caller's `PayloadRedactor` fails or changes the export value.

Core validation helpers return the fixed labels `telemetry_trace`, `telemetry_report` and `telemetry_export` for the trace, report and export invariants above; storage maps any model validation failure to `telemetry_payload`. Core trace validation is fail-closed over the `source_ref` grammar and source/kind match, the per-source correlation presence and value rules, the fixed source rank and the within-source equal-timestamp order above; core report validation enforces the label rules, the weighted cache hit-rate formula, the zero-denominator `unknown` rule, the `uncached = input - cache_read` sum relation, the shared subagent known/unknown label and the cost bucket ordering and record counts.

Required tables: `tasks`, `events`, `task_attempts`, `task_delegations`, `task_handovers`, `step_outcomes`, `context_cache_observations`, `route_selection_explanations`, `failover_decisions`, `extension_worker_runs`. Required columns include the identity, ordering, timestamp, label, token, cost, pricing, status, attempt, slot, session, effort and outcome columns read by the derivation; for `tasks` these include `task_id`, `project_id`, `status`, `step`, `version`, `wait_reason`, `updated_at`, `resume_policy`, `next_eligible_at`, `attempt`, `lease_epoch` and `steering_version`, so a partial task schema fails `telemetry_schema` before any row is read.

## Retention and deletion semantics

- The trace, report and export persist nothing: no table, row, event, audit entry or deletion path is added. They read the rows retained at call time.
- Event retention follows the existing task-scoped event retention floor: `prune_events_before(project, task, min_seq)` removes the task's older events and their FTS rows (including any `cost_evidence_recorded` event among them) and records the floor. Pruned events and pruned cost evidence disappear from the trace and report and are not reconstructed; the report aggregates only retained rows, the trace `truncated` flag refers to retained entries only, and a pruned `task_created` event leaves the status timeline incomplete so waiting time becomes `unknown` rather than being reconstructed. The replay floor and `ResyncRequired` semantics are unchanged.
- `task_attempts`, `task_delegations`, `task_handovers`, `step_outcomes`, `context_cache_observations`, `route_selection_explanations`, `failover_decisions` and `extension_worker_runs` are not event-pruned; they stay visible in the trace and report until their own existing deletion semantics apply.
- Project isolation: every query filters on `project_id` and `task_id`; a task in another project fails `task_not_found` or `project_mismatch` through the existing task load, and another project's rows never contribute to a trace, report or export.
- Configurable retention, bounded deletion commands, deletion audit rows and the CLI report/export/retention command group are the next slice and are carried forward.

## Redaction and privacy rules

- Default collection keeps metadata, counts, labels, bounded correlation tokens, currency and pricing snapshot version only; it never stores or emits prompts, raw outputs, message bodies, reasoning content, reasoning summaries, tool arguments or raw tool outputs.
- No hidden chain-of-thought content is stored, read or emitted: the only reasoning-related value is the numeric `reasoning_tokens` count in token totals, and no field name, key or record carries reasoning text.
- `export_task_telemetry` applies the caller's `PayloadRedactor` to the complete export JSON value and compares it with the original: a failing redactor or any change (a registered secret appearing anywhere in the export) fails closed with `telemetry_redaction` and returns no export. Identity tokens are validated before any read.
- A canary value placed in fixture writes (as an identity, pricing version, note or actor) is refused by the existing write validators, and a byte scan of the serialized export, the SQLite database and its WAL file proves the canary never appears.

## Fixture scenario and verification

- `trace-usage` orchestrator fixture scenario (`synapbench orchestrator-fixture --scenario trace-usage`, registered in CI): one synthetic project and task across `queue`, `execution`, `waiting` (approval), `paused` and `provider_change` handover phases with two subagent slots (one nested, overlapping), step outcomes (`tool_call`, `failure`, `compression`), a checkpoint, a failover decision, provider-reported and estimated cache observations, and `measured`, `provider_reported`, `calculated`, `estimated` and `unknown` cost evidence. The scenario asserts the complete ordered 30-entry trace (every `source_ref`, kind, timestamp, phase, attempt, session, tool, subagent, state version and label against the hand-computed sequence), the hand-computed report totals per label and reason, cost buckets separated by currency, pricing snapshot version and label, the `unknown` requested effort and token sums, the bounded trace limit and truncation, a refusal matrix for identity, bounds, missing and foreign-project tasks, the read-only guarantee (task row, replayed events, cost evidence summary and event and audit-log row counts unchanged), retention pruning removing pruned evidence from the report, and canary absence in the export and database/WAL bytes. It prints one JSON object with the contract and schema versions, boolean check results and `canary_absent`.
- Integration tests in `synapbench-storage` and `synapbench-orchestrator` cover the validation matrix, label separation, cost currency and snapshot separation, cost bucket sums above the per-record bound, long delegation slot source refs and export, project isolation, retention pruning, no-state-change reads, stored-row tampering (cost payload, attempt mode, step kind, cache observation, timestamps, event seq, effort) and partial schema fail-closed parsing; unit tests in `synapbench-core` cover labelled-value invariants, phase mapping and the trace/report/export validation shapes including the source_ref grammar, correlation presence, within-source ordering, cache hit rate, uncached sum and subagent label rules. No test makes a live provider, network, credential or paid call.

## Cross-package integration

This contract integrates the recorded boundary telemetry of WP05–WP09. The package contracts own the records; this table and the bullets below record only the integrating side of the task trace and usage report.

| Package contract | Current package version | Telemetry versions | Storage and orchestrator modules |
|---|---|---|---|
| [Orchestrator](orchestrator-contracts.md) | `ORCHESTRATOR_CONTRACT_VERSION = 37` | 1 | `synapbench-storage::task_telemetry` reads `tasks`, `events`, `task_attempts`, `task_delegations`, `task_handovers`, `step_outcomes`; `synapbench-orchestrator::telemetry` |
| [Quota/failover](quota-failover-contracts.md) | `QUOTA_FAILOVER_CONTRACT_VERSION = 7` | 1 | `cost_evidence_recorded` events with their strict 16-key payload, `route_selection_explanations` and `failover_decisions` `selected_effort` |
| [Context engine](context-engine-contracts.md) | `CONTEXT_ENGINE_CONTRACT_VERSION = 6` | 1 | `context_cache_observations` labelled rows |
| [Extension](extension-contracts.md) | `EXTENSION_CONTRACT_VERSION = 6` | 1 | `extension_worker_runs` task-scoped timeout count |

- **WP05 (orchestrator, [orchestrator contract](orchestrator-contracts.md)):** consumes the task row, event ledger, attempts, delegation slots, handovers, step outcomes, route-selection explanations and failover decisions through their existing persisted shapes; no WP05 contract, event or schema change.
- **WP06 (quota and failover, [ADR 0048](../adr/0048-wp06-telemetry-boundary.md)):** consumes `cost_evidence_recorded` events with their strict 16-key payload, label rules, pricing snapshot and currency; the report keeps the label, currency and snapshot separation and adds per-snapshot buckets.
- **WP07 (context engine, [ADR 0052](../adr/0052-wp07-cache-inspector.md)):** consumes `context_cache_observations` with their `provider_reported` or `estimated` labels and aggregate cache tokens; per-observation hit rates stay in the WP07 boundary table and the report derives one weighted calculated hit rate over provider-reported observations only.
- **WP08 and WP09 ([ADR 0058](../adr/0058-wp08-telemetry-boundary.md), [ADR 0069](../adr/0069-wp09-provenance-registry-telemetry.md)):** WP08's index and retrieval telemetry is project-scoped rather than task-scoped and is consumed by the later project analytics slices, not by this task report. The only WP09 table read here is the task-scoped `extension_worker_runs` timeout count; WP09's broader telemetry stays with the later project analytics slices.

## Carried forward

Requested-effort recording; request-, tool-name- and workflow-level correlation ids; per-request latency, time-to-first-token, stream and total latency, throughput, finish reason and HTTP status; tool latency, CPU time, peak memory and non-extension timeouts; provider price tables and price refresh; configurable retention, bounded deletion commands, deletion audit and the CLI read/export/retention command group; WP10 instrumentation across WP03–09; Model Performance Registry and calibration; analytics aggregation, filters, comparison and UI (WP13); independent data-integrity and privacy review; WP15 review; Gates D and E.
