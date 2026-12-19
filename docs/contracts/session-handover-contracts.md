# Session rotation and provider-change handover contracts — v1

**Status:** version 1 contract (`SESSION_HANDOVER_CONTRACT_VERSION = 1`, orchestrator contract version 13, SQLite schema 13, core event `task_handover_recorded`) recorded 2026-12-17 under [ADR 0042](../adr/0042-wp05-session-handover.md); owner accepted the slice on 2026-12-17 with remote CI run 50142834406 on `24b497a`. It extends the [orchestrator contracts](orchestrator-contracts.md) and the [foundation contracts](foundation-contracts.md); the separate [WP04/WP05 handoff contract](handover-contracts.md) covers workflow-plan handoff, not task session/provider handover. Provider-native state (session IDs, caches, reasoning handles) is never authority and never stored; no handover call invokes a model, provider or worker, and no rows are backfilled.

## Durable records

Migration `0013_session_handover.sql` adds two append-only STRICT tables and rebuilds `task_attempts`:

- `task_handovers` keyed by `(project_id, task_id, handover_seq)` with `kind` in `session_rotation`/`provider_change`/`failover`, bounded `source_provider`, `source_model`, `target_provider`, `target_model`, bounded opaque host `source_session`/`target_session` labels, redacted `note`, required retained `checkpoint_version`, required provider-neutral `context_version`, `actor` and `recorded_at`. Rows are never deleted and no rows are backfilled.
- `task_context_snapshots` keyed by `(project_id, task_id, version)` with canonical provider-neutral `entries_json` (`[{kind, content}]`) and bounded redacted `loss_notes_json`. There are no provider session, cache or reasoning-handle columns and no backfill.
- `task_attempts` gains nullable `handover_seq`; legacy rows upgrade as `NULL`. The migration rebuilds `task_attempts` to extend `mode` with `handover` (`CHECK (mode <> 'handover' OR handover_seq IS NOT NULL)`) while preserving rows, the `(task_id, attempt_number)` key and dependent `task_delegations` rows; the migration runner disables foreign-key enforcement around migrations and re-validates with `PRAGMA foreign_key_check` before returning.

## Context snapshots

`record_context_snapshot(project_id, task_id, entries, loss_notes, clock, redactor)` appends the next project/task version (`MAX(version) + 1`) without changing task status, version or events. Entries are 1..=16, each `kind` a token (max 64 chars from `[A-Za-z0-9_.:-]`) and `content` 1..=512 non-control characters; loss notes are at most 16, each 1..=256 non-control characters. A failing or changing redaction fails closed with `handover_redaction`; invalid shape fails with `handover_context`; task/project mismatch uses the existing load errors. No model or worker call is made.

`context_snapshot(project, task, version)` returns the exact redacted entries and loss notes or `None`. Lossy provider-specific content is retained only as a redacted loss note; it is never reconstructed or fabricated into a canonical entry. The protected canonical context floor is conservative and deterministic: one token per UTF-8 byte of every canonical entry `kind` and `content` (`protected_context_floor(entries)`), so a target capacity below that floor can never hold the retained context without truncation. Protected context is never truncated.

## Handover validation and transition

`handover_task` is an explicit trusted-host call with fixed validation order, fixed `handover_*` labels and no partial writes:

1. schema fail-closed with `InvalidInput("session_handover_schema")` before migration 0013;
2. active emergency stop gate (`emergency_stop_active`);
3. project/task load (`task_not_found`/`project_mismatch`);
4. current task version (`version_conflict`);
5. unreleased halted-task gate (`emergency_stop_not_released`);
6. status eligibility (`handover_task_state`): only `paused`, `stopped`, `failed` and `cancelled` are eligible; `blocked`, `waiting`, `retrying`, `queued`, `running`, `draft`, `planning`, `verifying` and `completed` are refused, so handover never resumes blocked/waiting work, never clears a loop stop or escalation and never bypasses the emergency stop;
7. bounded actor token (`handover_actor`, max 128);
8. kind (`handover_kind`: `session_rotation`, `provider_change`, `failover`);
9. bounded route tokens (`handover_route`, max 128) and host session labels (`handover_session`, max 128), all using `[A-Za-z0-9_.:-]`;
10. kind semantics (`handover_unchanged`/`handover_kind`): `session_rotation` requires unchanged route and a changed session label; `provider_change` requires a changed provider or model route; `failover` requires a changed route or session label;
11. retained checkpoint in the same project/task (`handover_checkpoint_missing`) and canonical context snapshot in the same project/task (`handover_context_missing`);
12. target capacity from the trusted WP03 catalog fixture is present and at least the protected floor (`handover_context_too_small`), with no truncation and before any write or model call;
13. note shape (`handover_note`, 1..=256 non-control characters) and fail-closed redaction of actor, kind, routes, sessions, canonical entries, loss notes and note (`handover_redaction`); redaction must leave identity/context fields unchanged and only the note may change to its redacted form.

One immediate transaction closes the open attempt (`ended_at = now`), opens attempt `attempt + 1` in mode `handover` with `handover_seq`, stores attempt settings containing only references `{"handover_seq", "checkpoint_version", "context_version"}`, sets the task `queued` with cleared wait/eligibility fields, bumps the task version and appends `task_handover_recorded` plus `task_status_changed` with reason `handover_scheduled`. Prior checkpoints, evidence links, delegation slots/receipts, conflict records, journal rows, approvals, grants, leases, strategy changes and loop stops are left untouched. Replacement attempts copy no authority.

## Provider-neutral continuation boundary

The replacement attempt carries only references. Live WP02 revalidation still applies through the existing recovery/authority path: a grant revoked, consumed or expired between sessions blocks with `grant_revoked`/`grant_consumed`/`grant_expired` (existing lifecycle labels keep precedence); pending approvals stay pending and are never approved or consumed by handover; an old-session credential must pass a fresh probe and fails closed until re-probed; a missing WP02 store with non-empty refs fails closed (`authority_missing`). Confirmed effects stay single-effect through their idempotency keys; uncertain/dispatched effects reconcile through read-back with zero duplicate dispatch. A cleared provider cache or omitted provider session state still permits continuation from the canonical snapshot. Neither the API shapes, persisted rows, attempt settings, event payloads, listings nor fixture output contain provider session IDs, cache keys or reasoning handles. `list_handovers(project, task)` returns at most the 64 most recent records oldest first.
WP07 scope item 2 composes this boundary through `context_handover_task` and the read-only `context_continuation` in the [context-engine contract](context-engine-contracts.md) version 2 (orchestrator contract 21, SQLite schema 18 unchanged); this contract's v1 handover validation, route semantics and fixed labels stay unchanged. The WP06 failover application composes the same boundary through `apply_failover`'s build context source (orchestrator contract 35, quota/failover contract 6, context-engine contract 6, [ADR 0070](../adr/0070-wp05-wp06-wp07-handover.md)): it builds the canonical snapshot and one `provider_change` rotation atomically with the failover decision and handover; this contract's v1 validation, route semantics and fixed labels stay unchanged.

## Schema boundary

Every schema-13 API (`record_context_snapshot`, `context_snapshot`, `handover_task`, `list_handovers`) fails closed with `InvalidInput("session_handover_schema")` before migration 0013 (orchestrator label `invalid_input`); existing claim, finish and recovery paths remain guarded with `table_exists`/`column_exists` and keep working on schema 12, returning legacy attempts with `handover_seq = None`. Upgrades preserve existing rows and backfill no handover or snapshot rows. Local fixture evidence does not close WP05 or Gate C; WP06 stored-scope failover policy/health/telemetry slices (the failover handover invocation is wired by the WP06 slice-2 contract v2) and WP07 context engine/compression/rotation remain carried forward.
