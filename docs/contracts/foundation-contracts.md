# ImpKeeper foundation contracts (WP01)

**Status:** version 1 contracts for the foundation package, created 2026-12-16. These are reviewed contracts for later WP02+ integration, not a complete product API. Changes require a recorded version bump or an ADR.

## Schema and contract versions

Separate version constants live in `impkeeper-core` (Round 10 Q178):

| Contract | Constant | Current | Policy |
|---|---|---|---|
| SQLite schema | `DB_SCHEMA_VERSION` | 47 | Migration `0047_project_indexing.sql` adds the nullable `projects.indexing` column of the WP01 knowledge indexing opt-in ([registry contracts](registry-contracts.md#indexing-filters)). Migration `0046_setup_record.sql` adds the WP01 first-run setup record ([setup contracts](setup-contracts.md)). Migration `0045_conversation_proposals.sql` adds the WP18 task proposals of replies ([conversation contracts](conversation-contracts.md#proposals), ADR 0190). Migration `0044_conversation_tasks.sql` adds the WP18 conversation-to-task link ([conversation contracts](conversation-contracts.md#tasks), ADR 0188). Migration `0043_conversations.sql` adds the WP18 conversation, turn and event tables ([conversation contracts](conversation-contracts.md), ADR 0186). Migration `0042_project_registry.sql` adds the WP18 project and agent profile tables ([registry contracts](registry-contracts.md), ADR 0185). Migration `0038_task_forks.sql` added the WP05 checkpoint-fork link table (ADR 0179). Forward-only SQL migrations in `migrations/`, each applied once in a transaction and recorded in `schema_migrations`; unsupported downgrade requires a backup restore (WP02/WP15). Version 2 was added by WP02 `0002_security.sql` (audit log); version 3 was added by WP03 `0003_provider_catalog.sql` (provider catalog, consent, notifications, account routes, project provider constraints); version 4 was added by WP05 `0004_orchestrator.sql` (lease, resume/retry metadata, attempts, checkpoint history); version 5 was added by WP05 `0005_steering.sql` (steering version and steering records); version 6 was added by WP05 `0006_delegation.sql` (fenced root delegation slots); version 7 was added by WP05 `0007_nested_delegation.sql` (nested delegation parent slot and depth); version 8 was added by WP05 `0008_delegation_evidence.sql` (retained verified delegation evidence and explicit checkpoint links); version 9 was added by WP05 `0009_competing_writes.sql` (durable competing-write candidate and conflict records with explicit promotion/discard state); version 10 was added by WP05 `0010_loop_detection.sql` (host-recorded step outcomes, bounded loop-stop evidence and explicit strategy-change records); version 11 was added by WP05 `0011_triggers_scheduler.sql` (explicit triggers and append-only firing history); version 12 was added by WP05 `0012_emergency_stop.sql` (persistent global emergency stop, halt snapshots and release selections); version 13 was added by WP05 `0013_session_handover.sql` (session rotation and provider-change handover with provider-neutral context snapshots); version 14 was added by WP05 `0014_eta.sql` (source-labelled ETA bounds, derived values and agent hints); version 15 was added by WP06 `0015_quota_failover.sql` (quota snapshots, reservation ledger, failover decisions and circuit breakers); version 16 was added by WP06 `0016_route_scope_policy.sql` (route-scope settings and route-selection explanations); version 17 was added by WP06 `0017_route_health_clock.sql` (persistent route faults, explicitly configured active health checks and a forward-only clock watermark); version 18 was added by WP07 `0018_context_engine.sql` (project-scoped retained redacted context artifacts, semantic-compression counters and append-only rotation records); version 19 was added by WP07 `0019_context_profiles.sql` (global, project, agent and task context profiles with narrowing precedence); version 20 was added by WP07 `0020_context_inspector_cache.sql` (append-only labelled provider cache observations with the stable-prefix digest); version 21 was added by WP08 `0021_project_knowledge.sql` (project knowledge records, derived project index entries and state, exclusions and deletion log); version 22 was added by WP08 `0022_knowledge_branch_scopes.sql` (branch/worktree-scoped index entries, state and exclusions preserving schema-21 derived rows); version 23 was added by WP08 `0023_knowledge_memory_lifecycle.sql` (memory kinds on knowledge records plus durable preference, global-promotion and review tables); version 24 was added by WP08 `0024_knowledge_retention_boundary.sql` (per-project retention policies, boundary settings and an append-only export audit); version 25 was added by WP08 `0025_knowledge_telemetry.sql` (append-only project-scoped index and retrieval telemetry observations for WP10); version 26 was added by WP09 `0026_extensions.sql` (extension installs, file inventories, permission reviews, scoped activations and an append-only extension audit); version 27 was added by WP09 `0027_extension_lockfile.sql` (extension lockfile revisions, offline package cache, blocked versions, update notifications an extended append-only audit decision set with an UPDATE-rejecting lock revision trigger); version 28 was added by WP09 `0028_extension_workers.sql` (executable extension worker runs, project-scoped MCP server registrations, health checks and tool calls with UPDATE-rejecting history triggers and the extended append-only audit decision set); version 29 was added by WP09 `0029_extension_hooks_workflows.sql` (project-scoped hooks, hook invocation history, agent templates, workflow templates, workflow runs, nodes and append-only node attempts with UPDATE-rejecting history triggers and the extended append-only audit decision set); version 30 was added by WP09 `0030_extension_provenance_telemetry.sql` (compatibility assessments, provenance, append-only advisories/revocations, staged offline registry entries and SDK descriptors, developer-mode sessions and append-only validations, and the append-only extension telemetry boundary with UPDATE-rejecting triggers and the extended append-only audit decision set); version 31 was added by WP17 `0031_activity_achievements.sql` (profile-scoped app events, profile-wide achievement unlocks and notice marks); version 32 was added by WP05 `0032_drift_stagnation.sql` (append-only versioned goal contracts, checkpoint attempt bindings, checkpoint progress reports, bounded drift findings and stagnation stop records); version 33 was added by WP02 `0033_approval_store.sql` (durable bounded approval records with explicit scope, status, expiry, decision and actor columns); version 34 was added by WP06 `0034_plan_quota_window_label.sql` (nullable bounded provider-declared plan-quota window label on quota snapshots, ADR 0119); version 35 was added by WP10 `0035_telemetry_retention.sql` (STRICT per-project `telemetry_retention_policies` retention policy table, ADR 0137); version 36 was added by WP05 `0036_resource_leases.sql` (STRICT append-only `resource_leases` named-resource fenced lease ledger, ADR 0149); version 37 was added by WP05 `0037_task_impact_budget.sql` (STRICT append-only `task_impact_ledger` per-task impact ledger, ADR 0151) |
| Stored event envelope/payload | `EVENT_SCHEMA_VERSION` | 1 | Additive fields within a major version; breaking changes bump the version with a documented deprecation window. |
| REST/JSON API | `API_SCHEMA_VERSION` | 1 | Versioned OpenAPI/typed contract; breaking changes bump with a documented deprecation window. |
| Replay cursor | `CURSOR_VERSION` | 1 | Version prefix in the cursor string; unknown versions are rejected (`UnsupportedVersion`). |

`impkeeper-storage` asserts during tests that the latest migration version equals `DB_SCHEMA_VERSION`.

## Event envelope and replay

Events are redacted, append-only rows in `events` with an FTS5 mirror in `events_fts`. Each event has:

```
{
  "seq": 12,                 // monotonic per database, replay cursor anchor
  "project_id": "project-a",
  "task_id": "task-1",
  "type": "task_status_changed", // snake_case EventType
  "payload": { ... },        // redacted before persistence
  "state_version": 3,        // task state version at the event
  "created_at": 1767225600,  // injected clock, Unix seconds UTC
  "schema_version": 1
}
```

Invariants:

- A task state change and its event rows commit in the same SQLite transaction (ADR 0002). A failure or simulated crash before commit leaves neither; after commit both. Optimistic concurrency rejects a stale `expected_version`.
- Checkpoints store progress/evidence and the event sequence in the same transaction as their `checkpoint_saved` event; they never store authority.
- `replay(project, task, cursor)` returns events with `seq > cursor.seq` in ascending order, with no gaps within the task stream and no duplicates. The returned `next_cursor` is signed.
- Cursors are HMAC-SHA256 signed and bound to `(project_id, task_id, seq)`. Tampered, cross-project, cross-task, malformed and future cursors are rejected. The cursor-signing key is stored in `metadata` for the foundation fixture; vault-backed key management is WP02 work.
- When a retention floor makes the gap between cursor and retained events explicit, replay returns `ResyncRequired` instead of silently skipping events.
- `search_events(project, query)` quotes caller text as an FTS5 phrase and filters by project so another project's records cannot match.

## Event types and task states

Current `EventType` values: `task_created`, `task_status_changed`, `task_steered`, `task_strategy_changed`, `task_goal_recorded`, `resource_lease_changed`, `impact_budget_changed`, `task_handover_recorded`, `eta_updated`, `failover_decision_recorded`, `route_selection_explained`, `cost_evidence_recorded`, `context_rotated`, `checkpoint_saved`, `effect_prepared`, `effect_dispatched`, `effect_confirmed`, `effect_rejected`, `effect_uncertain`, `effect_reconciled`, `effect_compensated`, `owner_interaction_recorded`, `restart_recovery_recorded`, `achievement_unlocked`. The last three are profile-scoped app events stored in the append-only `app_events` table of the [activity-achievements contract](activity-achievements-contracts.md) (schema 31), not project task-stream events.

Current `TaskStatus` values: `draft`, `queued`, `planning`, `running`, `waiting`, `waiting_for_approval`, `waiting_for_quota`, `retrying`, `verifying`, `paused`, `reconciling`, `stopped`, `completed`, `failed`, `cancelled`, `blocked` (WP05 added `draft`, `planning`, `waiting`, `retrying`, `verifying` and `stopped`; see the [orchestrator contracts](orchestrator-contracts.md) for wait reasons and resume policies).

Reasoning content is never stored as event content; only presence/usage counters are recorded through `cost_evidence_recorded` events (WP06 contract version 5, Round 10 Q190). Rotation decisions are recorded through `context_rotated` events without storing provider session identifiers, cache keys or reasoning handles (WP07 context-engine contract version 2, Round 6 Q83 and Round 12 Q207). Cache observations store only labelled numeric cache token counts, a stable-prefix SHA-256 digest and an actor, never prompt content, provider session identifiers, cache keys or reasoning handles (WP07 context-engine contract version 4, Round 6 Q91 and Round 10 Q190). The five-configuration fixture benchmark records only labelled fixture estimates and keeps validated completion and quality `not_measured` (WP07 context-engine contract version 5, Round 6 Q93). Project knowledge records store only redacted titles, content and sources with fixed layer, provenance, sensitivity, retention and revision fields (WP08 project-knowledge contract version 1, Round 6 Q85–Q90 and Round 7 Q109); branch/worktree index scopes, on-demand freshness, scope pruning, the unresolved-contradiction flag and the injected deterministic semantic scorer boundary follow project-knowledge contract version 2 (WP08 scope item 2, Round 19 Q258–Q261); memory kinds, durable preference capture, approval-bound global promotion and sensitive/quarantine review follow project-knowledge contract version 3 (WP08 scope item 3, Round 6 Q85/Q86, Round 7 Q109); per-project retention and purge, authorization-gated project deletion, redacted export with append-only audit, opt-out/one-sided consent the aggregate-only cross-project boundary follow project-knowledge contract version 4 (WP08 scope item 4, Round 6 Q88/Q90, Round 7 Q109, Round 19 Q261); index/retrieval telemetry observations, the fixed semantic-backend status probe and parser/redaction fuzz and cross-project gates follow project-knowledge contract version 5 (WP08 scope item 5, Round 6 Q85/Q88, Round 10 Q190, Round 19 Q259). Extension installs record package identity, integrity digests, redacted manifests and file inventory metadata only, never script or asset content, and grant nothing; reviews, scoped activations and the append-only audit follow the [extension contract](extension-contracts.md) version 1 (WP09 scope item 1, Round 8 Q116–Q135); project lockfile revisions, the offline package cache, blocked versions, explicit update notifications and append-only rollback that cannot restore revoked access follow extension contract version 2 (WP09 scope item 2, Round 8 Q119/Q122/Q126–Q128).

## Effect journal and recovery contract

Journal states: `prepared → dispatched → confirmed | rejected | uncertain | reconciled | compensated`.

- Intent is persisted (`prepared`) before dispatch; `dispatched` is persisted before calling the external effect so a crash after the remote effect leaves a recoverable `dispatched` row. `idem_key` is stable across retries and the receiver deduplicates on it.
- `recover_task` behavior:
  - `prepared`: left for the normal path (`SkippedPrepared`).
  - `dispatched` + `ReadBack::Applied`: mark `reconciled` and append `effect_reconciled` without dispatch (`ConfirmedFromReadBack`).
  - `dispatched` + `ReadBack::NotApplied`: retry only under the same `idem_key`, then confirm (`RetriedConfirmed`).
  - `dispatched` + `ReadBack::Unavailable | Ambiguous`: mark `uncertain`, move the task to `reconciling` with `wait_reason = reconciliation_required`, and make zero automatic retries (`MarkedUncertain`).
  - `uncertain` and final states: skipped; an uncertain effect waits for an owner reconciliation path (WP05).
- The fixture receiver lives in a separate SQLite database (`effect_receiver`) with `applied_count` to prove a single effect across a crash.

## Deterministic test interfaces

- `Clock` (`SystemClock`, `FixedClock`) is injected into storage and clocks; tests use fixed instants including explicit Europe/Berlin DST transitions and never sleep.
- `IdGenerator` and `RandomSource` are injected; deterministic implementations are used in fixtures. System randomness reads `/dev/urandom`.
- `PayloadRedactor` / `Redactor` redacts registered secrets before persistence; a failing redactor aborts the surrounding transaction (fail-closed). Fixtures verify canaries are absent from SQLite files, WAL/SHM and replay exports.

## Live provider call guard and CI gates

- `LiveCallPolicy` denies live provider calls unless `IMPKEEPER_ALLOW_LIVE_CALLS=1` and a valid route-aware, currency-neutral `IMPKEEPER_LIVE_ROUTES` rule set is configured ([live-smoke contracts](live-smoke-contracts.md), contract version 3, Round 20 Q262–Q265/Q269; the live HTTPS transport, explicit `live-smoke` command and the experimental subscription OAuth routes with their local token store stay opt-in and owner-executed, [live smoke runbook](../runbooks/live-smoke.md)); the pre-existing EUR ceiling variable was removed and authorizes nothing. Default CI runs `impkeeper assert-live-calls-disabled`, which fails if an environment accidentally authorizes any live route (Round 10 Q170/Q187).
- Defined CI checks (`.github/workflows/ci.yml`):
  1. Conventional Commit subject + DCO `Signed-off-by` check on the pushed/PR range (`scripts/check-commits.sh`).
  2. `cargo fmt --all -- --check`
  3. `cargo clippy --workspace --all-targets --all-features -- -D warnings`
  4. `cargo test --workspace --all-targets --locked` (includes migration/FTS5, atomic transaction, replay/cursor, crash/recovery, redaction-canary, deterministic time/DST, docs-link and live-call-guard tests)
  5. `cargo build --workspace --release --locked`
  6. Reproducible migration and replay: `impkeeper migrate`, `impkeeper-fixture demo`
  7. Live-call guard (`assert-live-calls-disabled`)
  8. `cargo-deny check` with `deny.toml` (licence allowlist from Q184, advisories, wildcards, sources)
  9. Gitleaks secret scan with `.gitleaks.toml`

## Layout

- `crates/impkeeper-core`: contracts and deterministic primitives (no network calls).
- `crates/impkeeper-context`: WP07 pure deterministic context filters, pressure/rotation engine, fixture benchmark baseline and five-configuration fixture benchmark (no network calls).
- `crates/impkeeper-storage`: SQLite migrations, atomic state/events, replay, FTS5, journal/recovery, fixture receiver.
- `crates/impkeeper-security`: WP02 policy, approvals, vault, broker, audit chain, paths/browser fixture, scanner, remote boundary and sandbox (see [security contracts](security-contracts.md)).
- `crates/impkeeper-providers`: WP03 provider adapters, capability registry/consent, decision contracts, fixture transport/server and the explicit live HTTPS transport (see [provider contracts](provider-contracts.md), [live-smoke contracts](live-smoke-contracts.md)).
- `crates/impkeeper-orchestrator`: WP05 durable queue/lease flow, checkpoint validation, task controls and restart recovery (see [orchestrator contracts](orchestrator-contracts.md)).
- `crates/impkeeper-cli`: `impkeeper` binary with `migrate`, `replay`, `assert-live-calls-disabled`, `audit-verify`, `doctor` (read-only offline installation checks, see [doctor contracts](doctor-contracts.md)), `security-fixture`, `provider-fixture`, `live-smoke-fixture`, `live-smoke` (explicit owner-run, refused by default), `subscription-auth` (experimental subscription OAuth login/import into the local token store), `subscription-fixture`, `orchestrator-fixture`, `usage-report` (fixture-backed WP10 trace and labelled usage report read, redacted `--export` and bounded `--canary` scan, see [telemetry contracts](telemetry-contracts.md)), `telemetry-prune` (explicit bounded dry-run/confirmed WP10 task event retention deletion, with the `--policy` bound), `retention-policy` (explicit per-project WP10 telemetry retention policy set/clear/show), `scan-canaries`.
- `crates/impkeeper-fixture`: synthetic fixture binary (`demo`, `crash-after-effect`, `recover`).
- `migrations/0001_foundation.sql`: foundation schema; `migrations/0002_security.sql`: append-only audit log (WP02); `migrations/0003_provider_catalog.sql`: provider catalog/consent tables (WP03); `migrations/0004_orchestrator.sql`: lease/attempt/checkpoint-history lifecycle (WP05); `migrations/0005_steering.sql`: steering version and steering records (WP05).
- TypeScript workspace setup is deferred to WP12 because no real TypeScript package exists yet (avoids empty scaffolding per Round 2 Q14).
