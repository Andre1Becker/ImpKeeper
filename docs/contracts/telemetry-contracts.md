# Telemetry contracts

| Field | Value |
|---|---|
| Telemetry contract | `TELEMETRY_CONTRACT_VERSION = 5` |
| Event schema | `EVENT_SCHEMA_VERSION = 1` |
| SQLite schema | `DB_SCHEMA_VERSION = 50` (migrations `0039`–`0049` from later packages, `0050_knowledge_experience.sql` from WP08 [ADR 0201](../adr/0201-wp08-experience-memory.md), `0040_compression_signals.sql` from WP07 [ADR 0181](../adr/0181-wp07-compression-compatibility.md), `0043_conversations.sql` from WP18 [ADR 0186](../adr/0186-wp18-conversation-core.md); schema 38 via `0038_task_forks.sql`, ADR 0179; schema 37 via `0037_task_impact_budget.sql`; schema 36 via `0036_resource_leases.sql`, ADR 0149; schema 35 via `0035_telemetry_retention.sql`, ADR 0137) |
| Owner | [WP10 Telemetry and analytics](../packages/WP10-telemetry-analytics.md) |
| Latest change | Version 5, 2026-12-29, [ADR 0200](../adr/0200-wp07-runner-compression-compatibility.md): count-only `compression_signals` usage-report field over the active compression-compatibility signals and applying saturation markers; no migration, event type or UI change |
| History and evidence | [Version changelog](changelog/telemetry-contracts.md), [WP10 slice evidence](../packages/evidence/WP10-telemetry-analytics-slices.md) |
| Document format | [ADR 0116](../adr/0116-contract-document-format.md) |

## Scope

This contract defines the derived, fixture-backed read models over the existing event ledger and boundary telemetry of WP10 scope item 1: one linked task trace, one usage report, one redacted export, one project analytics read model, their CLI read/export/retention surface, configurable per-project telemetry retention policies and append-only deletion and policy audit rows. Version 3 adds exactly one SQLite table (`telemetry_retention_policies`, migration `0035_telemetry_retention.sql`, schema 35), no event type, no backend write path beyond the policy row and the audit rows, no UI or live read-model server; all data is derived from rows recorded by the existing WP05, WP06, WP07 and WP09 slices and every scenario is fixture-only.

- The contract covers the record shapes, correlation IDs, the five-label vocabulary and its per-value rules, pricing snapshot and cost rules, aggregation and comparison definitions, export format, retention and deletion semantics, the per-project retention policy record, the deletion and policy audit rows, redaction rules, the fixture scenario and the CLI `usage-report`/`telemetry-prune`/`retention-policy` surface (WP10 scope item 1 and scope item 4 first part, [Round 10](../round-10-decisions.md) Q190, [work plan](../work-plan/telemetry.md)).
- The read path is a pure projection: `impkeeper-storage::task_telemetry` reads the retained rows of one project and task and writes nothing — no event, row, audit entry, schema change, lease, approval, grant, budget or authority change. `impkeeper-orchestrator::telemetry` exposes read-only wrappers with the same guarantees. The CLI opens an existing database read-only for report, trace, export, dry-run prune and `retention-policy --show` (never creating or migrating it); `retention-policy --set`/`--clear` writes only the project's policy row and its metadata-only `policy_change` audit row, and only a confirmed `telemetry-prune --confirm` appends its `telemetry_prune` audit row and deletes bounded task events. No call invokes a provider, model, worker, network, credential or paid route.
- Version constants: `TELEMETRY_CONTRACT_VERSION = 5`; `DB_SCHEMA_VERSION = 50` (version 5 adds no migration); unchanged by version 5: `EVENT_SCHEMA_VERSION = 1`, `AUDIT_SCHEMA_VERSION = 1`, `API_SCHEMA_VERSION = 1`, `CURSOR_VERSION = 1`, `PROVIDER_CONTRACT_VERSION = 8`, `QUOTA_FAILOVER_CONTRACT_VERSION = 9`, `ORCHESTRATOR_CONTRACT_VERSION = 53`, `CONTEXT_ENGINE_CONTRACT_VERSION = 7` and the product API, UI and UI-contract versions. Version 5 moves `RUNNER_CONTRACT_VERSION` to 39 (ADR 0200).
- Version 5 adds no SQLite table, migration or event type: the usage report gains the count-only `compression_signals` field over the existing compression-signal tables (schema 40, [ADR 0181](../adr/0181-wp07-compression-compatibility.md)).
- Out of scope in v5: schedules or background retention, automatic or scheduled deletion and automatic policy application, deletion of non-event telemetry tables; instrumentation across WP03–09, Model Performance Registry, analytics beyond the [project read model](#project-analytics-read-model-v4), analytics UI (WP13), price tables and live provider evidence.

## Labels and value rules

Every value carries one of the five `TelemetryLabel` values from `impkeeper-core::quota`: `measured`, `provider_reported`, `calculated`, `estimated` or `unknown`.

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
- Recorded rows are revalidated fail-closed before aggregation: token bounds and consistency (`cache_read ≤ input`, `reasoning ≤ output`, derived `uncached = input - cache_read`), pricing version, currency, rate and cost bounds, cost-label rules, note bounds, attempt mode, step outcome kind, task status and wait reason values, event seq positivity and non-negative event timestamps, effort row seq, timestamp and effort token, and non-negative attempt timestamps. Every required row field and every stored cost evidence payload is validated before any accumulation or checked sum, so a malformed, missing or inconsistent stored row fails `telemetry_payload` ahead of `telemetry_overflow` and without a partial result.

## Record shapes

### Task trace

`TaskTrace` exact keys: `contract_version` (`4`), `project_id`, `task_id`, `limit` (`1..=256`), `truncated` (boolean) and `entries`.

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

`UsageReport` exact keys: `contract_version` (`5`), `project_id`, `task_id`, `elapsed_seconds`, `waiting_seconds`, `waiting_by_reason`, `token_totals`, `cache_observations`, `cache_hit_rate_percent`, `requested_effort`, `effective_effort`, `cost`, `task_outcome`, `attempts`, `retries`, `restarts`, `tool_calls`, `errors`, `timeouts`, `compressions`, `compression_signals`, `checkpoints`, `rotations`, `failovers`, `confirmed_effects`, `rejected_effects`, `uncertain_effects`, `subagent_spans`, `subagent_open`, `subagent_aggregate_seconds`, `subagent_parallel_seconds`.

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
| `compression_signals` | `LabelledCount`, `calculated`: active `context_compression_signals` rows of the task's project (`cleared_at IS NULL`) plus active `context_compression_saturations` rows that apply to the task (`cleared_at IS NULL` and scope `project` or the task's own task scope). Cleared rows, other tasks and other projects do not count. Metadata only: model, action, actor and any content never appear in the report. |
| `timeouts` | `LabelledCount`, `calculated`: `extension_worker_runs` rows of the project with `scope_kind = 'task'`, `scope_id = task_id` and `outcome = 'timeout'`. Project- and other-scope worker timeouts are not attributable to the task and are excluded. |
| `checkpoints`, `rotations`, `failovers`, `confirmed_effects`, `rejected_effects`, `uncertain_effects` | `LabelledCount`, `calculated`: retained events of type `checkpoint_saved`, `context_rotated`, `failover_decision_recorded`, `effect_confirmed`, `effect_rejected`, `effect_uncertain`. |
| `subagent_spans`, `subagent_open` | `LabelledCount`, `calculated`: `task_delegations` rows of the task; rows still in state `started`. |
| `subagent_aggregate_seconds` | `LabelledCount`, `calculated`: sum of `finished_at - started_at` over finished slots (states `verified`, `required_failed`, `optional_failed` with `finished_at` present); `unknown` when no slot is finished. Report validation requires `subagent_aggregate_seconds` and `subagent_parallel_seconds` to carry the same known/unknown label and requires both `unknown` when `subagent_spans` is `0`. |
| `subagent_parallel_seconds` | `LabelledCount`, `calculated`: union length of the finished slot intervals; `unknown` when no slot is finished; shares its known/unknown label with `subagent_aggregate_seconds`. |

### Aggregation definitions

- **Status timeline:** starts at the `task_created` event with status `queued` at its `created_at`; each `task_status_changed` event in event `seq` order gets a monotonic effective timestamp (the running maximum of transition `created_at` values up to that event), closes the current interval at the next transition's effective timestamp or the latest recorded timestamp for the final transition, and opens the next status from the event's `to` status. Intervals therefore never overlap, a transition stamped below the running maximum closes zero seconds, and a negative timestamp fails `telemetry_payload`. These effective timestamps drive the waiting-time intervals only; trace `phase` lookup uses the recorded transition timestamps (`phase_for_event` by event `seq`, non-event entries by the highest-`seq` transition with `created_at` at or before the entry timestamp). `to` must parse as a `TaskStatus`; a `waiting` event's `reason` must parse as a `WaitReason`; any other payload reason is an optional string.
- **Waiting reasoning:** `waiting` uses its `WaitReason` string (`input`, `approval`, `credential`, `quota`, `budget`, `dependency`, `resource`); `waiting_for_approval` → `approval`; `waiting_for_quota` → `quota`; `paused` → `paused`; `blocked` → `blocked`; `retrying` → `retry`. Every other status accrues no waiting time.
- **Queue vs waiting:** `queued` is queue time and does not count as waiting.
- **Comparison:** values are comparable only within the same label and, for cost, within the same currency and pricing snapshot version; `unknown` values are never compared as zero and never counted as success or failure.
- **Out-of-order effective-clock timestamps:** quota-wait, failover-decision and failover-application, attempt and resume writers stamp their rows with the forward-only effective clock (`max(raw clock, clock watermark)`), while the other writers use the raw clock, so a recorded timestamp may decrease between consecutive event sequences while the watermark is ahead ([ADR 0164](../adr/0164-wp10-out-of-order-clock-telemetry.md)). Readers order events by `seq`, use the status timeline's running maximum timestamp, compute `elapsed_seconds` from the retained minimum and maximum timestamps and allow a handover `task_attempts` row with `ended_at < created_at`. Attempt and session correlation keep their timestamp rule (`task_attempts.created_at ≤ recorded_at`, `task_handovers.recorded_at ≤ recorded_at`), so an entry recorded before an ahead-stamped handover attempt or handover row correlates to the earlier attempt or session; event phases use event `seq` and non-event phases use the highest-`seq` transition at or before their timestamp. Negative timestamps, malformed rows and payloads, and the prune non-prefix boundary refusal stay fail-closed.
- **Checked arithmetic:** every sum uses checked addition; overflow or more than `MAX_TELEMETRY_COST_BUCKETS` buckets fails `telemetry_overflow` and returns no partial report.

### Export

`TelemetryExport` exact keys: `contract_version` (`5`), `export_format` (`json`), `project_id`, `task_id`, `trace`, `usage_report`.

- Format: one compact single-line UTF-8 JSON object in declaration key order (`serde_json::to_string`, no trailing newline), containing only the keys above. `trace`, `usage_report` and every nested record carry exactly their documented keys; the ids and the trace's `project_id`/`task_id` must equal the export ids and every trace correlation id must match. Any extra, missing or inconsistent key fails `telemetry_export` (storage: `telemetry_payload`).
- No prompt, raw output, event payload body, message text, reasoning content, reasoning summary, tool argument or raw tool output exists anywhere in the export; the export carries metadata, counts, labels, bounded tokens, currency and pricing snapshot version only.

### Retention policy

`TelemetryRetentionPolicy` exact keys: `contract_version` (`5`), `project_id`, `max_event_age_seconds` (`1..=MAX_TELEMETRY_RETENTION_AGE_SECONDS = 315_360_000`), `policy_version` (`>= 1`) and `updated_at` (non-negative Unix seconds).

- One strict record per project in the STRICT `telemetry_retention_policies` table (`project_id` primary key, `max_event_age_seconds` between 1 and 315_360_000, `policy_version >= 1`, `updated_at >= 0`, `schema_version = 1`). A project has at most one policy; no row means no policy is stored and nothing is applied on a schedule, automatically or in the background.
- `validate_telemetry_retention_policy` (and `TelemetryRetentionPolicy::validate`) fails closed with the fixed label `telemetry_policy` for a wrong `contract_version`, an identity token outside 1–128 characters of `[A-Za-z0-9_.:-]`, `max_event_age_seconds` outside `1..=315_360_000`, a `policy_version` of `0` or a negative `updated_at`.
- Storage API (`impkeeper-storage::task_telemetry`): `Database::set_telemetry_retention_policy(project_id, max_event_age_seconds, now_unix_seconds)` validates identity (`telemetry_identity`) and bounds (`telemetry_limit`), applies the shared schema guard (`telemetry_schema`), validates the stored row (`telemetry_policy`) and upserts in one immediate transaction, setting `policy_version` `1` for a new row or `policy_version + 1` for an existing row with `updated_at = now`; a failed transaction rolls back leaving the previous row and version intact. `Database::clear_telemetry_retention_policy(project_id)` returns whether a row existed (`telemetry_identity` on an invalid id); `Database::telemetry_retention_policy(project_id)` is the read path and writes nothing. Every entry point validates the stored row fail-closed with `telemetry_policy` — including the row's `schema_version = 1` column — and any produced record that fails validation returns `telemetry_policy`. Upgrading a schema-34 database preserves every existing row and backfills nothing.
- `telemetry_retention_cutoff(now_unix_seconds, max_event_age_seconds)` in `impkeeper-core::telemetry` resolves `now - max_event_age_seconds` and returns `None` when the resolved bound is not positive.

### Prune report

`TelemetryPruneReport` exact keys: `contract_version` (`5`), `project_id`, `task_id`, `before_unix_seconds` (positive Unix seconds), `max_rows` (`MAX_TELEMETRY_PRUNE_ROWS = 256`), `dry_run` (boolean), `eligible_events`, `pruned_events`, `eligible_cost_evidence` (all `u64`), `cutoff_seq` (`u64` or `null`) and `retention_floor_min_seq` (`u64` or `null`).

- `eligible_events` counts the named task's retained events with `created_at < before_unix_seconds`; `eligible_cost_evidence` counts the eligible events of type `cost_evidence_recorded`; `pruned_events` is `0` when `dry_run` is true and equals `eligible_events` after a confirmed call (both `0` when none is eligible).
- `cutoff_seq` is one above the highest eligible event sequence (`null` when no event is eligible); `retention_floor_min_seq` is the persisted retention floor after the call (`null` when no floor is recorded). Core validation enforces `before_unix_seconds > 0`, `max_rows = 256`, `eligible_events ≤ max_rows`, the `pruned_events` rules, `cutoff_seq` presence exactly when `eligible_events > 0` and, once rows are pruned, a floor at least `cutoff_seq`; a dry-run after an earlier confirmed prune reports the persisted floor even when it is below a newer `cutoff_seq` because it prunes nothing. Failure returns `telemetry_prune` (storage: `telemetry_payload`). With the CLI `--policy` mode `before_unix_seconds` carries the bound resolved from the stored policy (`now_unix_seconds - max_event_age_seconds`); the report keys and every rule above are otherwise unchanged.

## Project analytics read model (v4)

The data side of [Round 9 Q156](../round-9-decisions.md): a derived, read-only projection over the retained rows of one project ([ADR 0187](../adr/0187-wp10-project-analytics-read-model.md)). It persists nothing and contains identifiers, fixed tokens, labels, counts and timestamps only; prompts, goals, outputs, notes, reasoning content and event payload bodies are never copied.

### Request

| Input | Rule |
|---|---|
| `project_id` | Bounded token of 1–128 characters of `[A-Za-z0-9_.:-]`; `global` is refused. |
| `captured_at` | Non-negative unix second; the CLI uses the system clock. |
| `window` | Exact keys `start_at`, `end_at`; `0 ≤ start_at < end_at ≤ captured_at`. The interval is `[start_at, end_at)`. |
| `comparison` | `null` or a window of the same shape with `end_at ≤ window.start_at` (an earlier period). |
| `filters` | At most 8 rows with exact keys `dimension`, `value`, strictly ascending by dimension order (`provider`, `model`, `agent`, `tool`, `extension`, `task_status`), then value, and unique. `value` is 1–128 characters of `[A-Za-z0-9_.:/@-]`. |

Version 4 supports only `task_status` with a `TaskStatus` value, because retained rows do not attribute the other dimensions; any other dimension or status value is refused `telemetry_analytics_filter`. A task matches when the status of its latest transition by event `seq` with `created_at ≤ window.end_at` equals one of the values (several rows are alternatives); `task_created` counts as `queued`. The same task set, selected at the primary window end, is used for the comparison window. A task whose transitions were all pruned matches no filter. The filter boundary is deliberately separate from counting: a transition exactly at `window.end_at` counts for the filter (`created_at ≤ window.end_at`) but lies outside the half-open counting window `[window.start_at, window.end_at)`.

### Record shapes

- `AnalyticsReadModel` exact keys: `contract_version` (`4`), `project_id`, `captured_at`, `window`, `comparison`, `filters`, `categories`.
- `categories` holds exactly 11 rows in this order: `overview`, `tasks`, `models`, `providers`, `agents`, `context`, `skills`, `tools`, `financial`, `optimization`, `system_resources`. Row exact keys: `category`, `metrics`, `breakdown`, `truncated`.
- Metric exact keys: `id`, `unit`, `totals`, `comparison`. At most 8 per category, unique, in metric vocabulary order. `totals` and `comparison` are lists of `LabelledCount` in the label order `measured`, `provider_reported`, `calculated`, `estimated`, `unknown`, at most one entry per label. `comparison` is empty without a comparison window. A metric with neither is omitted.
- Breakdown row exact keys: `key` (1–128 characters of `[A-Za-z0-9_.:-]`), `label`, `value`. At most 16 rows, strictly ascending by key; the first 16 keys in ascending order are kept. `truncated` is `true` exactly when 16 rows are present, so exactly 16 available rows also report `true`.
- `value` is `null` exactly when `label = unknown`. Labels are never summed into one entry.

### Metric vocabulary and aggregation sources

Identifiers and units match the [analytics view contract](analytics-view-contracts.md). Only window rows contribute.

| Metric | Unit | Source in version 4 | Categories |
|---|---|---|---|
| `records` | `count` | Retained events, `calculated`. | `overview` |
| `tasks_completed`, `tasks_failed` | `count` | `task_status_changed` transitions to `completed` or `failed`, `calculated`. | `overview`, `tasks` |
| `attempts`, `retries` | `count` | `task_attempts` rows by `created_at`; retries are mode `retry`; `calculated`. | `tasks` |
| `elapsed_seconds`, `waiting_seconds` | `seconds` | Not emitted. | — |
| `input_tokens`, `output_tokens`, `cache_read_tokens` | `tokens` | `cost_evidence_recorded` events, summed per recorded token label. | `financial` |
| `tool_calls`, `errors` | `count` | `step_outcomes` rows of kind `tool_call` or `failure` by `recorded_at`, `calculated`. | `tools` |
| `cost_micros` | `micros` | `cost_evidence_recorded` events, summed per recorded cost label. | `financial` |
| `cache_hit_rate_percent` | `percent` | `floor(cache_read * 100 / input)`, `calculated`. | `context` |
| `context_rotations` | `count` | `context_rotated` events, `calculated`. | `context` |
| `worker_runs`, `optimization_proposals`, `resource_seconds` | `count`, `count`, `seconds` | Not emitted. | — |

- A count of `0` means no matching retained row. It says nothing about pruned or unrecorded activity.
- Token and cost totals: a recorded `0` stays `0`. Records without the value add one `unknown`/`null` entry next to the valued labels. No records give no metric.
- Cache hit rate: uses the records of one label that carry both cache-read and input tokens, `measured` if it has a positive input sum, otherwise `provider_reported`. The two are never combined and `estimated` evidence is never used. When evidence rows exist but no rate can be derived, the entry is `unknown`.
- Currency: when the two windows together hold more than one pricing currency, `cost_micros` has no valued total in either list (only the `unknown` entry where unvalued records exist), so the metric can be absent.

### Breakdown sources

| Category | Key | Value |
|---|---|---|
| `tasks` | task id | Retained events of the task in the window, `calculated`. |
| `context` | rotation reason | Rotations in the window, `calculated`. |
| `financial` | `<currency>:<cost label>` | Cost sum of the window in that currency and label, with that label. |

Breakdown rows cover the primary window only. Other categories are empty.

### Validation order, labels and read-only guarantee

1. Request shape (`telemetry_analytics`), then filter support (`telemetry_analytics_filter`).
2. `telemetry_schema`: the shared schema guard.
3. Rows of the project's tasks are read in one consistent snapshot. A malformed row of any task in the project, filtered or not, fails `telemetry_payload`; all of them are parsed before any sum.
4. Checked sums fail `telemetry_overflow`.
5. The produced model is validated; core returns `telemetry_analytics` or `telemetry_analytics_filter`, storage maps a failure to `telemetry_payload`.

No partial model is returned. The projection writes no row, event or audit entry and changes no task or authority. Every query is restricted to the requested project; rows of another project never contribute or appear. Cost per call grows with the retained rows of the project; there is no paging or row cap.

### Carried forward

Product API and UI binding with a mapping to the WP12 parser payload; window-aware `elapsed_seconds` and `waiting_seconds`; `worker_runs`, `optimization_proposals`, `resource_seconds` and attribution for `models`, `providers`, `agents` and `skills`; filter dimensions other than `task_status`; export and a `--canary` output guard; a row or time bound for large projects; live evidence.

## CLI surface

Three subcommands in `crates/impkeeper-cli` (`impkeeper` binary) expose the read models, the retention policy and the bounded prune over a real database. None creates or migrates a database, none makes a network or provider call, and none writes outside a confirmed prune, a policy set/clear with its audit row, the explicit export target or the confirmed prune audit row.

### `impkeeper usage-report`

Flags: `--db <PATH>` (required, existing SQLite database), `--project <ID>` (required), `--task <ID>` (optional in the flag list but required by this contract version: omitting it fails closed with `telemetry_identity`), `--json` (compact single-line JSON instead of human text), `--trace` (emit the `TaskTrace` record instead of the `UsageReport`; default is the report), `--limit <N>` (trace/export limit, default `256`, valid `1..=256`), `--export <PATH>` (write the `TelemetryExport` file in addition to the stdout view) and repeatable `--canary <VALUE>` (at most `MAX_TELEMETRY_CANARIES = 16` non-empty values of 1..=`MAX_TELEMETRY_CANARY_CHARS = 256` characters, registered with the `Redactor` and `SecretScanner`, never echoed to stdout or stderr; use `--canary=VALUE` when the value begins with a hyphen).

- JSON output: `UsageReport` (default) or `TaskTrace` (`--trace`) with exactly the record keys above and no wrapper object; `contract_version = 5`.
- Human output: deterministic lines carrying `project`, `task`, the contract version and every field with its label (`label=value` for known `LabelledCount`/`LabelledText` values and bare `unknown`, never `0` or `unknown=unknown`, for unknown values), fixed-order waiting reasons, per-label token rows with `unknown` for `null` sums, cache rows, `cache_hit_rate_percent`, effort lines, cost record counts and `currency pricing_snapshot_version label records=N cost_micros=M` bucket lines, outcome and count lines with their labels. Trace human output prints `limit`, `truncated`, `entries` and one line per entry with ordinal, `source_ref`, `kind`, `recorded_at`, `state_version`, `label`, phase, attempt, session, subagent, tool, request and workflow (`unknown` when `null`).
- Read order: identity (`telemetry_identity`), limit including the `--canary` count (`telemetry_limit`), database open (`telemetry_database`), schema (`telemetry_schema`), task load (`task_not_found`/`project_mismatch`), payload (`telemetry_payload`), overflow (`telemetry_overflow`), canary value validation and redaction (`telemetry_redaction`), export target existence (`telemetry_export_exists`) and export write (`telemetry_io`).
- Stdout canary guard: when `--canary` is supplied, checks the complete rendered report or trace in either format before writing stdout or creating an export. It checks the rendered bytes for raw and supported encoded canaries and checks decoded JSON keys and values as well. A match or redaction failure refuses the output rather than changing the record: exit `1`, only `error: telemetry_redaction` on stderr, no stdout bytes and no export created or overwritten. A clean view is emitted unchanged. Without `--canary`, ordinary stdout is unchanged.
- Export: canary values are validated and registered with the redactor and scanner after the data load succeeds; computes the export through `export_task_telemetry` with the `--canary` redactor and then runs `impkeeper_security::scanner::guarded_export` over the complete export value with the same scanner; requires the serialized bytes to equal the contract single-line `TelemetryExport` JSON (compact, no trailing newline) and contain no registered canary; checks the target path does not exist (`telemetry_export_exists`) only after every check passed, creates the target with exclusive create and removes the file if writing fails (no partial or leaky file). Any redactor change, scanner match or canary validation failure returns `telemetry_redaction` and writes nothing; an existing target is never overwritten.

### `impkeeper telemetry-prune`

Flags: `--db <PATH>` (required, existing SQLite database), `--project <ID>` (required), `--task <ID>` (required by this contract version: omitting it fails closed with `telemetry_identity`), exactly one of `--before <UNIX_SECONDS>` (explicit positive Unix second bound) or the boolean `--policy` (resolve the bound from the project's stored retention policy; both or neither is a clap usage error), `--confirm` (perform deletion; without it the command is a read-only dry-run) and `--json`.

- With `--policy` the stored policy is read through the shared schema guard and validated fail-closed: a missing policy returns `telemetry_policy_missing`, an invalid stored row returns `telemetry_policy`, and the bound is resolved from the system clock as `now_unix_seconds - max_event_age_seconds` (`before_unix_seconds`); a resolved bound `<= 0` returns `telemetry_prune_refused`. Dry-run opens the database read-only and writes nothing.
- `--confirm` appends exactly one metadata-only audit row to the same database's append-only `audit_log` chain before the deletion transaction (audit-first): `project_id = Some(project)`, `actor = "operator"`, `action = "telemetry_prune"`, `target = <task id>`, `outcome = "confirmed"`, detail with exact keys `before_unix_seconds`, `eligible_events`, `eligible_cost_evidence` and `cutoff_seq` (`null` when no event is eligible) — never any event payload, note, prompt, goal text or secret value. The appended row verifies through the audit hash chain; an audit append or verification failure returns `telemetry_audit` and leaves the events untouched. A dry-run writes no audit row.
- Output: `TelemetryPruneReport` exact keys as JSON or deterministic human lines with `project`, `task`, `before_unix_seconds`, `max_rows`, `mode` (`dry_run` or `confirmed`), `eligible_events`, `pruned_events`, `eligible_cost_evidence`, `cutoff_seq` (`unknown` when `null`) and `retention_floor_min_seq` (`unknown` when `null`).
- Refusals: `--before <= 0`, a non-positive resolved `--policy` bound and ambiguous non-prefix timestamp boundaries return `telemetry_prune_refused`; more than `256` eligible events return `telemetry_limit`; missing database/unreadable file returns `telemetry_database`; schema mismatch returns `telemetry_schema`; task load and payload failures keep their fixed labels. No argument combination deletes without `--confirm`; no row outside the named `(project_id, task_id)` and `created_at < before_unix_seconds` bound is ever deleted. Nothing runs on a schedule, automatically or in the background.

### `impkeeper retention-policy`

Flags: `--db <PATH>` (required, existing SQLite database), `--project <ID>` (required), exactly one of `--set <SECONDS>`, `--clear` or `--show` (none or more than one is a clap usage error) and `--json`. The command never creates or migrates a database: `--show` opens it read-only, and `--set`/`--clear` run the file, schema and stored-policy checks on a read-only connection and open the existing database read-write only after those checks pass, so a refused call (schema mismatch, invalid stored policy) or a clear-when-absent never opens the file writable, never changes its journal mode and leaves it byte-for-byte unchanged. Setting or clearing a policy never deletes events and never runs a schedule or background job.

- Output: `--json` prints one compact single-line JSON object with exact top-level keys `contract_version` (`5`), `project_id` and `policy` (`null` or an object with exact keys `max_event_age_seconds`, `policy_version`, `updated_at`). Human output prints deterministic lines: the contract-version line `impkeeper retention policy (telemetry contract 5)`, `project: <id>` and either `policy: none` or the three lines `max_event_age_seconds:`, `policy_version:` and `updated_at:`. Success exits `0`.
- Read/validation order: identity (`telemetry_identity`), `--set` bounds `1..=315_360_000` (`telemetry_limit`), database (`telemetry_database`), schema (`telemetry_schema`), stored policy validation (`telemetry_policy`), policy audit append and chain verification (`telemetry_audit`, set/clear only), mutation, output. The checks up to and including stored-policy validation run on a read-only connection; the database is opened read-write only after they pass.
- `--set` appends a metadata-only audit row before the mutation: `project_id = Some(project)`, `actor = "operator"`, `action = "policy_change"`, `target = "telemetry_retention_policy"`, `outcome = "set"`, detail `{"max_event_age_seconds": N, "policy_version": V}` where `V` is the next policy version. `--clear` appends one row with `outcome = "cleared"` and detail `{"policy_version": V}` (the cleared row's version) before deleting the row; clearing when no policy exists writes no audit row and makes no change. An audit append or verification failure returns `telemetry_audit` with no policy change. `--show` writes no audit row.

### `impkeeper analytics-report`

`impkeeper analytics-report --db <PATH> --project <ID> --window-start <SECONDS> --window-end <SECONDS> [--comparison-start <SECONDS> --comparison-end <SECONDS>] [--filter task_status=<VALUE>]... [--json]`

- Opens an existing database read-only; never creates or migrates one.
- Order: filter syntax (`telemetry_analytics` without `=`, `telemetry_analytics_filter` for an unknown dimension), request validation, `telemetry_database`, then the read order of the [read model](#project-analytics-read-model-v4).
- `--json` prints the model as one compact line; otherwise a human summary starting `impkeeper analytics report (telemetry contract 5)`.
- Success exits `0`; a refusal prints `error: <label>` to stderr, nothing to stdout, and exits `1`; usage errors, including one comparison bound without the other, exit `2`.
- No `--export` and no `--canary` in version 5.

### Exit codes and failure labels

Exit code `0` on success, `1` on any fail-closed refusal with a single `error: <label>` line on stderr (never echoing a canary value), and `2` for clap usage errors (unknown subcommand/flag, missing required flag, non-numeric value). `--before` and `--set` accept signed numeric literals, so a non-positive value reaches validation (`telemetry_prune_refused` for `--before <= 0`, `telemetry_limit` for `--set` outside `1..=315_360_000`) instead of being read as a flag; non-numeric literals stay usage errors.

| Label | Condition |
|---|---|
| `telemetry_identity` | Invalid or missing `--project`/`--task` identity token, or `--task` omitted. |
| `telemetry_limit` | `--limit` outside `1..=256`, more than 16 `--canary` values, or more than `MAX_TELEMETRY_PRUNE_ROWS` eligible prune rows. |
| `telemetry_database` | Database path missing, unreadable or not a SQLite database; the CLI never creates one. |
| `telemetry_schema` | Schema version differs from `DB_SCHEMA_VERSION = 50`, the `schema_migrations` table is missing, or a required table or column is missing. |
| `task_not_found` | Task absent or not visible in the database. |
| `project_mismatch` | Task exists under another project. |
| `telemetry_payload` | Malformed, missing or inconsistent stored row or payload, or an invalid produced record. |
| `telemetry_overflow` | Checked sum or cost bucket bound exceeded. |
| `telemetry_redaction` | Redactor failure or change, scanner match, or invalid/empty/oversized canary value. |
| `telemetry_export_exists` | Export target path already exists; the existing file is left unchanged. |
| `telemetry_io` | Export file write failure; any partial file is removed. |
| `telemetry_prune_refused` | Non-positive `--before`, non-positive resolved `--policy` bound, or non-prefix timestamp boundary where a lower sequence is not older than the bound. |
| `telemetry_policy` | Invalid stored or produced retention policy record (contract version, identity token, bounds, `policy_version < 1`, negative `updated_at` or stored `schema_version != 1`). |
| `telemetry_policy_missing` | `telemetry-prune --policy` on a project with no stored retention policy. |
| `telemetry_audit` | Policy or deletion audit append or hash-chain verification failure; the policy mutation or event deletion is not performed. |
| `telemetry_analytics` | Invalid analytics request (malformed window, comparison or `captured_at`, invalid project identity, more than 8, duplicate, unordered or malformed filters, a `--filter` argument without `=`, or only one comparison bound) or an invalid produced analytics model. |
| `telemetry_analytics_filter` | Unsupported filter dimension (`provider`, `model`, `agent`, `tool`, `extension`), unknown dimension or `task_status` value, or a filter shape refused by the filter rules. |

## Validation order, bounds and fixed labels

Read path (`task_trace`, `task_usage_report`, `export_task_telemetry`), fixed order:

1. `telemetry_identity`: `project_id` and `task_id` are identity tokens of 1–128 characters of `[A-Za-z0-9_.:-]`.
2. `telemetry_limit`: trace/export `limit` outside `1..=256`.
3. `telemetry_schema`: a required table or column is missing (the read fails closed instead of returning partial data).
4. Task load: `task_not_found` or `project_mismatch`.
5. `telemetry_payload`: malformed, missing or inconsistent stored row or payload, malformed status timeline, invalid attempt mode, step kind or observation row, negative timestamps, or a produced trace, report or export that fails its core validation.
6. `telemetry_overflow`: checked sum or bucket bound exceeded.
7. `telemetry_redaction`: export only — the caller's `PayloadRedactor` fails or changes the export value.

Retention policy write path (`set_telemetry_retention_policy`), fixed order: `telemetry_identity`, `telemetry_limit` (`max_event_age_seconds` in `1..=315_360_000`), `telemetry_schema`, stored-row validation (`telemetry_policy`), one immediate transaction upsert (`telemetry_policy` when the produced record fails validation; a failed transaction rolls back leaving the previous row and version intact). Clear path: `telemetry_identity`, `telemetry_schema`, stored-row validation (`telemetry_policy`), delete. The CLI `retention-policy` order is the order in its section above (`telemetry_identity`, `telemetry_limit`, `telemetry_database`, `telemetry_schema`, `telemetry_policy`, `telemetry_audit`, mutation); `--set`/`--clear` perform the read-only checks through stored-policy validation before opening the database read-write for the audit append and mutation. The CLI `telemetry-prune` with `--before` keeps the accepted order (identity, non-positive bound, database, schema, task load and prune validation); with `--policy` it adds the stored-policy read after the schema guard: `telemetry_identity`, database, `telemetry_schema`, `telemetry_policy`/`telemetry_policy_missing`, resolved bound `telemetry_prune_refused` (through the pure helper `resolve_policy_bound`), then the accepted task load, bound and prefix checks, and for `--confirm` the audit append and verification (`telemetry_audit`) before the deletion; a confirmed prune computes its plan and runs every guard on a read-only connection and opens the database read-write only after the audit row passed, so every guard-refused call leaves journal mode and file bytes unchanged; a broken-chain audit failure may have appended the audit row while events stay untouched.

Core validation helpers return the fixed labels `telemetry_trace`, `telemetry_report`, `telemetry_export` and `telemetry_policy` for the trace, report, export and retention policy invariants above; storage maps any model validation failure to `telemetry_payload` (except the retention policy record, which keeps `telemetry_policy`). Core trace validation is fail-closed over the `source_ref` grammar and source/kind match, the per-source correlation presence and value rules, the fixed source rank and the within-source equal-timestamp order above; core report validation enforces the label rules, the weighted cache hit-rate formula, the zero-denominator `unknown` rule, the `uncached = input - cache_read` sum relation, the shared subagent known/unknown label and the cost bucket ordering and record counts.

Required tables: `tasks`, `events`, `task_attempts`, `task_delegations`, `task_handovers`, `step_outcomes`, `context_cache_observations`, `context_compression_signals`, `context_compression_saturations`, `route_selection_explanations`, `failover_decisions`, `extension_worker_runs`, `telemetry_retention_policies` (`project_id`, `max_event_age_seconds`, `policy_version`, `updated_at`, `schema_version`) and `audit_log` (`seq`, `project_id`, `actor`, `action`, `target`, `outcome`, `detail_json`, `created_at`, `prev_hash`, `hash`, `schema_version`). Required columns include the identity, ordering, timestamp, label, token, cost, pricing, status, attempt, slot, session, effort, signal (`context_compression_signals`: `project_id`, `signal_seq`, `task_id`, `model`, `action`, `actor`, `created_at`, `cleared_at`, `cleared_by`; `context_compression_saturations`: `project_id`, `marker_seq`, `scope`, `task_id`, `model`, `action`, `actor`, `created_at`, `cleared_at`, `cleared_by`) and outcome columns read by the derivation; for `tasks` these include `task_id`, `project_id`, `status`, `step`, `version`, `wait_reason`, `updated_at`, `resume_policy`, `next_eligible_at`, `attempt`, `lease_epoch` and `steering_version`, so a partial task schema fails `telemetry_schema` before any row is read.

## Retention and deletion semantics

- The trace, report and export persist nothing: no table, row, event, audit entry or deletion path is added by a read. They read the rows retained at call time.
- Event retention follows the existing task-scoped event retention floor: `prune_events_before(project, task, min_seq)` removes the task's older events and their FTS rows (including any `cost_evidence_recorded` event among them) and records the floor. Pruned events and pruned cost evidence disappear from the trace and report and are not reconstructed; the report aggregates only retained rows, the trace `truncated` flag refers to retained entries only, and a pruned `task_created` event leaves the status timeline incomplete so waiting time becomes `unknown` rather than being reconstructed. The replay floor and `ResyncRequired` semantics are unchanged.
- `task_attempts`, `task_delegations`, `task_handovers`, `step_outcomes`, `context_cache_observations`, `route_selection_explanations`, `failover_decisions` and `extension_worker_runs` are not event-pruned; they stay visible in the trace and report until their own existing deletion semantics apply.
- Project isolation: every query filters on `project_id` and `task_id`; a task in another project fails `task_not_found` or `project_mismatch` through the existing task load, and another project's rows never contribute to a trace, report or export.
- Bounded deletion command: `impkeeper telemetry-prune` deletes only the named task's events with `created_at < before_unix_seconds` through the existing task-scoped retention floor (events, their FTS rows and the floor in one transaction), at most `MAX_TELEMETRY_PRUNE_ROWS = 256` eligible rows per call. It is a read-only dry-run unless `--confirm` is passed, refuses `telemetry_limit` above the row bound and `telemetry_prune_refused` for a non-prefix timestamp boundary (a task event with a sequence below the cutoff that is not older than the bound), never deletes rows of another project or task and is never automatic, scheduled or run in the background. `eligible_cost_evidence` counts eligible `cost_evidence_recorded` events; pruned cost evidence disappears from the trace and report as above.
- Per-project retention policy: each project has at most one stored `TelemetryRetentionPolicy` row (schema 35, `telemetry_retention_policies`); `--set` replaces the row and increments `policy_version` (`1` for a new row), `--clear` removes it and `--show` reads it without writing, opening the database read-only. The policy row, its `policy_change` audit rows and the `telemetry_prune` deletion audit rows carry metadata only (identity tokens, counts, timestamps and versions), never event payloads, notes, prompts, goals or secret values, and are appended audit-first so an audit failure leaves the policy or the events unchanged. Policies are explicit operator actions; nothing applies a policy on a schedule, automatically or in the background, and a policy record never deletes events.
- A confirmed prune appends exactly one `telemetry_prune` audit row to the same database's `audit_log` chain before the bounded deletion transaction; a dry-run and every call refused before the audit append appends no audit row; a broken-chain audit verification refusal may have appended one row before failing, with events and policy unchanged. `AUDIT_SCHEMA_VERSION` stays `1` and the hash-chain format is unchanged; `AuditAction::TelemetryPrune` serializes as `telemetry_prune` and policy set/clear reuse `AuditAction::PolicyChange` (`policy_change`). The retained audit rows stay append-only: SQLite triggers reject UPDATE and DELETE and chain verification detects tampering.
- Scheduled retention, automatic policy application, deletion of the non-event telemetry tables and automatic deletion are carried forward.

## Redaction and privacy rules

- Default collection keeps metadata, counts, labels, bounded correlation tokens, currency and pricing snapshot version only; it never stores or emits prompts, raw outputs, message bodies, reasoning content, reasoning summaries, tool arguments or raw tool outputs.
- No hidden chain-of-thought content is stored, read or emitted: the only reasoning-related value is the numeric `reasoning_tokens` count in token totals, and no field name, key or record carries reasoning text.
- `export_task_telemetry` applies the caller's `PayloadRedactor` to the complete export JSON value and compares it with the original: a failing redactor or any change (a registered secret appearing anywhere in the export) fails closed with `telemetry_redaction` and returns no export. Identity tokens are validated before any read.
- The CLI `--export` path additionally runs `impkeeper_security::scanner::guarded_export` with the `--canary` scanner over the complete export value and refuses to create the target file when the redactor fails or any registered canary (raw or encoded) would survive; every check happens before the exclusive file creation and a failed write removes the partial file, so a refusal leaves no file and an existing target is never overwritten.
- A canary value placed in fixture writes (as an identity, pricing version, note or actor) is refused by the existing write validators; a canary stored through a supplied redactor appears only as `[REDACTED]` in the checkpoint state and history rows, and a byte scan of the serialized export, the SQLite database and its WAL file (with the WAL file present) proves the canary never appears in raw form.
- Retention policy identities, bounds, versions, timestamps and audit details are metadata-only: an invalid identity carrying a canary fails `telemetry_identity` before any database open or write, the policy row and every new audit detail carry no event payload, note, goal or free text, and a byte scan of the database and its WAL file proves the fixture canary never reaches a policy row, an audit detail or any stored byte in raw form.

## Fixture scenario and verification

- `trace-usage` orchestrator fixture scenario (`impkeeper orchestrator-fixture --scenario trace-usage`, registered in CI): one synthetic project and task across `queue`, `execution`, `waiting` (approval), `paused` and `provider_change` handover phases with two subagent slots (one nested, overlapping), step outcomes (`tool_call`, `failure`, `compression`), a checkpoint, a failover decision, provider-reported and estimated cache observations, one recorded compression-compatibility signal and `measured`, `provider_reported`, `calculated`, `estimated` and `unknown` cost evidence. The scenario asserts the complete ordered 30-entry trace (every `source_ref`, kind, timestamp, phase, attempt, session, tool, subagent, state version and label against the hand-computed sequence), the hand-computed report totals per label and reason, cost buckets separated by currency, pricing snapshot version and label, the `unknown` requested effort and token sums, the bounded trace limit and truncation, a refusal matrix for identity, bounds, missing and foreign-project tasks, the read-only guarantee (task row, replayed events, cost evidence summary and event and audit-log row counts unchanged), retention pruning removing pruned evidence from the report, and canary absence in the export and database/WAL bytes. It also covers the retention policy record (set, version increment on re-set, show, clear and clear-when-absent with no audit row) and the confirmed bounded prune resolving its bound from the stored policy and writing exactly one `telemetry_prune` audit row through the same helper as the CLI under audit-first ordering with a valid hash chain; the schema-35 policy table, `audit_log` and schema-drift guard refusals are covered by the storage and real-process CLI tests rather than the fixture scenario. It prints one JSON object with the contract and schema versions, boolean check results (`trace_ok`, `report_ok`, `bounded_ok`, `canary_absent`, `no_bodies_ok`, `redaction_ok`, `refusals_ok`, `read_only_ok`, `retention_ok`, `retention_policy_ok`, `deletion_audit_ok`).
- Integration tests in `impkeeper-storage` and `impkeeper-orchestrator` cover the validation matrix, label separation, cost currency and snapshot separation, cost bucket sums above the per-record bound, long delegation slot source refs and export, project isolation, retention pruning, no-state-change reads, stored-row tampering (cost payload, attempt mode, step kind, cache observation, timestamps, event seq, effort) and partial schema fail-closed parsing; unit tests in `impkeeper-core` cover labelled-value invariants, phase mapping and the trace/report/export validation shapes including the source_ref grammar, correlation presence, within-source ordering, cache hit rate, uncached sum and subagent label rules. Real-process CLI integration tests in `crates/impkeeper-cli/tests/telemetry_cli.rs` run `impkeeper usage-report` and `impkeeper telemetry-prune` in a subprocess over a migrated synthetic SQLite fixture: report human and JSON output with exact keys, label separation, cost currency and pricing snapshot version and `unknown` values, trace output and bounded truncation, export contract single-line format and an actual redacted stored canary absent from the export, database and WAL bytes, fail-closed redaction and existing-target refusal with no file, export write failure without a partial file, prune dry-run versus confirmed counts and a dry-run after a confirmed prune with remaining eligible events, row-bound and prefix-boundary refusals, project/task isolation, invalid arguments, missing database, missing `schema_migrations` table and schema mismatch exit codes for both commands, and a tampered stored row failing `telemetry_payload`. Real-process CLI tests in `crates/impkeeper-cli/tests/telemetry_cli.rs` additionally run `impkeeper retention-policy` (set/show/clear JSON and human output, version increment on re-set, `policy_change` audit rows with chain verification, out-of-range and negative `--set` `telemetry_limit`, invalid identity, missing database, schema mismatch and missing tables, usage errors, canary refusal, schema-mismatch and tampered-policy refusals and clear-when-absent leaving journal mode and database bytes unchanged, and a broken-chain `--clear` leaving the stored policy row unchanged) and `impkeeper telemetry-prune --policy` (dry-run writing no audit row or deletion, confirmed writing exactly one `telemetry_prune` audit row with chain verification and the pruned events/floor, missing policy `telemetry_policy_missing`, `--before`/`--policy` conflict, negative `--before` reaching `telemetry_prune_refused`, confirmed refusal paths leaving the audit count and retention floor unchanged, audit-first `telemetry_audit` refusal leaving events untouched, and canary absence from policy, audit and database/WAL bytes), and storage tests cover the schema-34 to schema-35 upgrade preserving rows, policy round-trip and version increment, bounds/identity refusals, schema guard refusals, atomic upsert rollback on a forced update/insert failure and the read path writing nothing. No test makes a live provider, network, credential or paid call.

- `analytics-report` orchestrator fixture scenario (registered in CI): a task in each of two windows, another project's task, labelled, zero and unvalued evidence, the `task_status` filter and refusals; prints `categories_ok`, `labels_ok`, `comparison_ok`, `filter_ok`, `refusals_ok`, `isolation_ok`, `read_only_ok` and `canary_absent` with the contract and schema versions. Storage and real-process CLI tests cover the aggregation totals, truncation, tampering, overflow and CLI behaviour.

## Cross-package integration

This contract integrates the recorded boundary telemetry of WP05–WP09. The package contracts own the records; this table and the bullets below record only the integrating side of the task trace and usage report.

| Package contract | Current package version | Telemetry versions | Storage and orchestrator modules |
|---|---|---|---|
| [Orchestrator](orchestrator-contracts.md) | `ORCHESTRATOR_CONTRACT_VERSION = 54` | 1 | `impkeeper-storage::task_telemetry` reads `tasks`, `events`, `task_attempts`, `task_delegations`, `task_handovers`, `step_outcomes`; `impkeeper-orchestrator::telemetry` |
| [Quota/failover](quota-failover-contracts.md) | `QUOTA_FAILOVER_CONTRACT_VERSION = 9` | 1 | `cost_evidence_recorded` events with their strict 16-key payload, `route_selection_explanations` and `failover_decisions` `selected_effort` |
| [Context engine](context-engine-contracts.md) | `CONTEXT_ENGINE_CONTRACT_VERSION = 7` | 1, 5 | `context_cache_observations` labelled rows; active `context_compression_signals` project signals and `context_compression_saturations` markers applying to the task counted by `compression_signals` |
| [Extension](extension-contracts.md) | `EXTENSION_CONTRACT_VERSION = 7` | 1 | `extension_worker_runs` task-scoped timeout count |

- **WP05 (orchestrator, [orchestrator contract](orchestrator-contracts.md)):** consumes the task row, event ledger, attempts, delegation slots, handovers, step outcomes, route-selection explanations and failover decisions through their existing persisted shapes; no WP05 contract, event or schema change.
- **WP05 provider turns ([ADR 0163](../adr/0163-wp10-provider-token-usage-evidence.md)):** the headless runner writes the `provider_reported` token evidence this report reads, with `unknown` cost; the rule is in the [runner contract](runner-execution-contracts.md#provider-token-usage-evidence).
- **WP06 (quota and failover, [ADR 0048](../adr/0048-wp06-telemetry-boundary.md)):** consumes `cost_evidence_recorded` events with their strict 16-key payload, label rules, pricing snapshot and currency; the report keeps the label, currency and snapshot separation and adds per-snapshot buckets.
- **WP07 (context engine, [ADR 0052](../adr/0052-wp07-cache-inspector.md)):** consumes `context_cache_observations` with their `provider_reported` or `estimated` labels and aggregate cache tokens; per-observation hit rates stay in the WP07 boundary table and the report derives one weighted calculated hit rate over provider-reported observations only.
- **WP08 and WP09 ([ADR 0058](../adr/0058-wp08-telemetry-boundary.md), [ADR 0069](../adr/0069-wp09-provenance-registry-telemetry.md)):** WP08's index and retrieval telemetry is project-scoped rather than task-scoped and is consumed by the later project analytics slices, not by this task report. The only WP09 table read here is the task-scoped `extension_worker_runs` timeout count; WP09's broader telemetry stays with the later project analytics slices.

## Carried forward

Requested-effort recording; request-, tool-name- and workflow-level correlation ids; per-request latency, time-to-first-token, stream and total latency, throughput, finish reason and HTTP status; tool latency, CPU time, peak memory and non-extension timeouts; provider price tables and price refresh; scheduled retention, automatic policy application and deletion of non-event telemetry tables; WP10 instrumentation across WP03–09; Model Performance Registry and calibration; analytics dimensions, metrics, export and UI binding beyond the version 4 read model (see its carried-forward list); independent data-integrity and privacy review; WP15 review; Gates D and E.
