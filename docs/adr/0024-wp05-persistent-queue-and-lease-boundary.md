# ADR 0024 — Persist the WP05 task queue, fenced leases and versioned checkpoints before orchestration

- Status: accepted (WP05 first slice, 2026-12-17)
- Context: the [WP05 brief](../packages/WP05-orchestrator.md) requires a persistent queue, task state machine, checkpoints, leases and idempotent recovery (Round 5 Q55–Q68, Q73) before delegation, scheduling and the WP06/WP07 handover can integrate. The WP01 foundation has atomic task state/events, checkpoints and an effect journal, but no durable claim/lease fencing, attempt history, versioned checkpoint history or lifecycle controls.

## Decision

- Add migration `0004_orchestrator.sql` (`DB_SCHEMA_VERSION = 4`) with lifecycle columns on `tasks` (`resume_policy`, `next_eligible_at`, `attempt`, `lease_epoch`), `task_leases`, `task_attempts` and `checkpoint_history`.
- Put all durable SQL and transaction rules in `synapbench-storage` (`claim_next_task`, `heartbeat_lease`, `reclaim_stale_lease`, controls, attempts and checkpoint history) and keep typed checkpoint validation, revalidation ordering and the restart recovery pass in the new `synapbench-orchestrator` crate.
- Fence active work with a project-scoped FIFO claim and a monotonic owner/epoch lease. Heartbeats never change state or authority; stale owner/epoch, expired, missing and active leases have distinct fixed error labels. Recovery reclaims only expired/missing leases, reconciles journaled effects before replay, blocks ineligible tasks persistently with fixed reasons and resumes only tasks whose trusted revalidation facts are clear and all checks pass.
- Keep pause/stop/cancel/resume/retry/restart/complete/fail as optimistic-versioned state transitions that emit redacted events atomically; retry and restart create new attempts without erasing checkpoints, history or journal entries. Checkpoints reject unknown fields, never carry credentials or reasoning and are stored redacted with schema version.

## Consequences

- The WP05 durable lifecycle and restart/no-duplicate-effect acceptance scenario has reproducible local fixture evidence before delegation, scheduling and emergency-stop work.
- Waiting-task auto revalidation, steering invalidation, WP02 approval/grant/credential integration, delegation, triggers, loop detection, persistent emergency stop and WP06/WP07 handover remain open and must be exercised at the WP05 boundary before gate C.
