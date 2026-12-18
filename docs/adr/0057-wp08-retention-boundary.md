# ADR 0057 — Deletion, retention, redacted export and cross-project boundary

- Status: recorded 2026-12-18; local fixture and gate evidence recorded in the [WP08 brief](../packages/WP08-knowledge-memory.md); remote CI and owner review pending
- Decision scope: WP08 scope item 4, orchestrator contract 28, project-knowledge contract 4, SQLite schema 24 via migration `0024_knowledge_retention_boundary.sql`; no new event type
- Related: [project knowledge contracts](../contracts/project-knowledge-contracts.md), [orchestrator contracts](../contracts/orchestrator-contracts.md), [foundation contracts](../contracts/foundation-contracts.md), [WP08 brief](../packages/WP08-knowledge-memory.md), [ADR 0056](0056-wp08-memory-lifecycle.md), [Round 6 decisions](../round-6-decisions.md), [Round 7 decisions](../round-7-decisions.md), [Round 19 decisions](../round-19-decisions.md)

## Context

WP08 scope item 4 requires deletion and retention rules across layers and derived indexes, project deletion, redacted exports and audit, opt-out and one-sided consent semantics and strict isolation probes for the WP10/WP14 boundary without implementing analytics or scoring. Slice 3 recorded memory kinds, preference capture, promotion and review state, but records had no retention TTL policy or purge path, only single-record deletion existed, no redacted export or export audit existed, project opt-out had no durable setting or enforcement, and no cross-project aggregation boundary existed.

## Decision

- Migration `0024_knowledge_retention_boundary.sql` adds three STRICT tables with no backfill: `knowledge_retention_policies` keyed by `project_id` with positive bounded session/task/project TTLs (1..=31_536_000 seconds) and `updated_at`; `knowledge_boundary_settings` keyed by `project_id` with `opted_out`, `analytics_consent`, bounded `updated_by` and `updated_at`; and `knowledge_export_audit` keyed by `(project_id, export_id)` with `kind` in `project`/`aggregate`, bounded `actor`, `record_count`, `excluded_count` and `exported_at`, protected by append-only UPDATE/DELETE triggers.
- The pure `synapbench-knowledge::boundary` module records the fixed retention expiry precedence (`explicit_expiry`, then `retention_session_expired`/`retention_task_expired`/`retention_project_expired` from `created_at + ttl <= now`, persistent never TTL-expires), export eligibility precedence (quarantined, expired, restricted, sensitive unless opted in, included), the `analytics_sharing_enabled` consent rule (consent and not opted out) and deterministic export-eligible aggregate counting with fixed layer and verification buckets.
- `set_knowledge_retention_policy` and `knowledge_retention_policy` persist and read a project's TTL policy after schema, identity, actor, bounds and fail-closed redaction validation. `apply_knowledge_retention` deletes expired records across all six layers in one immediate transaction, writes deletion-log rows with the supplied authorization after refusing user-authored expiry without authorization (`knowledge_delete_authorization_required`), closes pending reviews of purged records and declines pending promotion requests and their linked preferences.
- `delete_project_knowledge` requires `authorized = true`, appends one deletion-log row per deleted record and removes every row of that project from all per-project knowledge tables, leaving the append-only deletion log, `global` memory and other projects untouched; a repeated call returns zero counts.
- `configure_knowledge_boundary` and `knowledge_boundary_settings` persist and read `opted_out` and opt-in `analytics_consent` (absent rows default to both false). A stored `opted_out = true` refuses indexing, rebuild, search and scored search with `knowledge_project_opted_out`, while listing, deletion, retention, freshness, scope pruning and owner export remain available.
- `export_project_knowledge` returns only the requested project's records in `knowledge_id` order with its index scope counts and active-scope exclusions, excludes quarantined, clock-expired, restricted and (unless opted in) sensitive records with fixed counters, redaction-checks the complete payload fail-closed, and records one append-only export-audit row per `(project, export_id)` with `knowledge_export_exists` for duplicates.
- `export_knowledge_aggregate` requires an explicit `min_group_size` (`knowledge_threshold_required` when missing or zero), requester consent (`knowledge_consent_missing` unless consented and not opted out), includes only consenting non-opted-out contributors, suppresses groups below the threshold with `below_threshold = true`, zero counts and no audit row, and otherwise returns only sorted project identifiers and per-layer/verification counts with an append-only audit row. No contributing project's records, identifiers, paths, sources or canary are returned.
- `DB_SCHEMA_VERSION` becomes 24, `ORCHESTRATOR_CONTRACT_VERSION` becomes 28 and `KNOWLEDGE_CONTRACT_VERSION` becomes 4 with no new event type. The `knowledge_schema` gate covers schema 23, partial eleven-table sets and drifted columns. The new `fixtures/knowledge/retention_boundary.json` fixture and `knowledge-retention` CLI scenario are registered in CI (33 scenarios) and legacy upgrade assertions move to schema 24.

## Consequences

- Retention, deletion, export and boundary consent are durable, redacted and deterministic without any model, embedding, vector, ranking or network call; all tables stay in the shared SQLite database (Round 19 Q261).
- One-sided analytics consent never includes a contributing project, excluded projects never change aggregate counts and no cross-project call returns another project's records.
- Retention TTLs are measured from record creation under a host-set project policy, not from WP05 task-lifecycle events; lifecycle-coupled retention and a scheduled purge remain carried forward.
- Export identifiers are unique per requesting/exported project across project and aggregate exports; suppressed below-threshold aggregates write no audit row, so their identifier remains reusable.
- Fixture-only limitation: no live embedding, ranking or provider evidence; WP08 scope item 5 (telemetry boundary), the planned WP12 Knowledge management view slice, WP09–WP15 and Gate D remain open.

## Alternatives rejected

- Purging via `delete_knowledge_record` loops: a per-record loop cannot enforce one-transaction rollback, review closure and promotion decline together.
- Letting a single project's consent authorize sharing another project's data: one-sided consent would leak a non-consenting project and violate strict isolation.
- Exporting raw stored rows without an eligibility and redaction pass: expired, restricted, sensitive and quarantined rows must be excluded and the payload redaction-checked fail-closed.
- Returning contributing record content in the aggregate export: the WP10/WP14 boundary receives counts only; analytics and scoring remain out of scope.
