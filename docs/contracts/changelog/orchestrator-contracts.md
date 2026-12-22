# Orchestrator contract changelog

Version history of the [orchestrator contract](../orchestrator-contracts.md). The contract document states only the current version; each slice that changes it adds one row here and updates the affected contract section. ADRs record the decisions and the [WP05 slice evidence](../../packages/evidence/WP05-orchestrator-slices.md) records tests and CI runs. Rows 15–34 and 36 integrate contracts owned by WP06–WP09; their details live in the linked package contracts.

The pre-restructure text, with one `Contract N` section per version, is kept in Git at [`a8074e2:docs/contracts/orchestrator-contracts.md`](https://github.com/Andre1Becker/SynapBench/blob/a8074e2/docs/contracts/orchestrator-contracts.md).

`CHECKPOINT_SCHEMA_VERSION = 1` has not changed since version 1. Schema is the SQLite schema version at the time of the contract version; commit hashes name the implementing commit. New event types are taken from `crates/synapbench-core/src/event.rs`; the foundation event set predates version 1 and the WP17 events (`achievement_unlocked`, `owner_interaction_recorded`, `restart_recovery_recorded`) landed without an orchestrator version change.

| Version | Date | ADR | Change | Schema | New migration | Package contract | New event type |
|---|---|---|---|---|---|---|---|
| 1 | 2026-12-17 | [0024](../../adr/0024-wp05-persistent-queue-and-lease-boundary.md) | Persist WP05 task queue leases and restart recovery (`ea62b80`) | 4 | `0004_orchestrator.sql` | — | — |
| 2 | 2026-12-17 | [0025](../../adr/0025-wp05-steering-and-authority-revalidation.md) | Add WP05 steering and authority revalidation (`213ad67`) | 5 | `0005_steering.sql` | — | `task_steered` |
| 3 | 2026-12-17 | [0029](../../adr/0029-wp05-delegation-join-blocking.md) | Block tasks on required delegation joins (`16f2a8e`) | 6 | — (`0006_delegation.sql` landed in `02be23d` before this version) | — | — |
| 4 | 2026-12-17 | [0030](../../adr/0030-wp05-delegation-dispatch-authority.md) | Revalidate WP02 authority before delegation dispatch (`4cf1e2b`) | 6 | — | — | — |
| 5 | 2026-12-17 | [0026](../../adr/0026-wp05-fixture-delegation-admission.md), [0031](../../adr/0031-wp05-worker-budget-deadline-meter.md) | Enforce worker budgets and deadlines through a host-owned meter (`06c8196`) | 6 | — | — | — |
| 6 | 2026-12-17 | [0032](../../adr/0032-wp05-dispatch-denial-block.md) | Block the fenced parent on host dispatch authority denial (`781f736`) | 6 | — | — | — |
| 7 | 2026-12-17 | [0033](../../adr/0033-wp05-nested-delegation-slots.md) | Persist nested durable delegation slots (`4f45c06`) | 7 | `0007_nested_delegation.sql` | — | — |
| 8 | 2026-12-17 | [0034](../../adr/0034-wp05-verified-delegation-evidence.md) | Retain verified delegation receipts and checkpoint links (`8e92030`) | 8 | `0008_delegation_evidence.sql` | — | — |
| 9 | 2026-12-17 | [0036](../../adr/0036-wp05-competing-write-conflicts.md) | Persist competing-write conflicts and explicit promotion (`f5f9e87`) | 9 | `0009_competing_writes.sql` | — | — |
| 10 | 2026-12-17 | [0037](../../adr/0037-wp05-loop-detection.md) | Detect repeated step outcomes and enforce bounded loop stops (`bff4f37`) | 10 | `0010_loop_detection.sql` | — | `task_strategy_changed` |
| 11 | 2026-12-17 | [0040](../../adr/0040-wp05-triggers-scheduler.md) | Persist explicit triggers and evaluate due schedules (`a50d7b6`) | 11 | `0011_triggers_scheduler.sql` | — | — |
| 12 | 2026-12-17 | [0041](../../adr/0041-wp05-emergency-stop.md) | Persist emergency stop with selective owner release (`3509978`) | 12 | `0012_emergency_stop.sql` | — | — |
| 13 | 2026-12-17 | [0042](../../adr/0042-wp05-session-handover.md) | Persist session rotation and provider-change handover (`24b497a`) | 13 | `0013_session_handover.sql` | `SESSION_HANDOVER_CONTRACT_VERSION = 1` | `task_handover_recorded` |
| 14 | 2026-12-17 | [0043](../../adr/0043-wp05-eta-values.md) | Derive source-labelled ETA values from recorded bounds (`1100ac9`) | 14 | `0014_eta.sql` | `ETA_CONTRACT_VERSION = 1` | `eta_updated` |
| 15 | 2026-12-17 | [0044](../../adr/0044-wp06-quota-failover-engine.md) | Add quota ledger, waiting state and failover engine (`f265546`) | 15 | `0015_quota_failover.sql` | `QUOTA_FAILOVER_CONTRACT_VERSION = 1` | `failover_decision_recorded` |
| 16 | 2026-12-18 | [0045](../../adr/0045-wp06-failover-integration.md) | Wire failover gates and atomic handover application (`1dd1ba1`) | 15 | — | `QUOTA_FAILOVER_CONTRACT_VERSION = 2` | — |
| 17 | 2026-12-18 | [0046](../../adr/0046-wp06-route-policy-scopes.md) | Persist route-scope policy, approvals and explanations (`44ba44a`) | 16 | `0016_route_scope_policy.sql` | `QUOTA_FAILOVER_CONTRACT_VERSION = 3` | `route_selection_explained` |
| 18 | 2026-12-18 | [0047](../../adr/0047-wp06-health-clock-gates.md) | Enforce persistent faults, active health and clock gates (`19eb45e`) | 17 | `0017_route_health_clock.sql` | `QUOTA_FAILOVER_CONTRACT_VERSION = 4` | — |
| 19 | 2026-12-18 | [0048](../../adr/0048-wp06-telemetry-boundary.md) | Emit labelled quota and cost telemetry evidence (`d50024e`) | 17 | — | `QUOTA_FAILOVER_CONTRACT_VERSION = 5` | `cost_evidence_recorded` |
| 20 | 2026-12-18 | [0049](../../adr/0049-wp07-context-engine.md) | Add deterministic context filters, artifacts and rotation engine (`93433b7`) | 18 | `0018_context_engine.sql` | `CONTEXT_ENGINE_CONTRACT_VERSION = 1` | `context_rotated` |
| 21 | 2026-12-18 | [0050](../../adr/0050-wp07-context-continuation.md) | Wire provider-neutral context continuation and combined handover (`bb690fa`) | 18 | — | `CONTEXT_ENGINE_CONTRACT_VERSION = 2` | — |
| 22 | 2026-12-18 | [0051](../../adr/0051-wp07-compression-profiles.md) | Add deterministic compression evaluation and context profiles (`857edf0`) | 19 | `0019_context_profiles.sql` | `CONTEXT_ENGINE_CONTRACT_VERSION = 3` | — |
| 23 | 2026-12-18 | [0052](../../adr/0052-wp07-cache-inspector.md) | Add context cache ordering, inspector data and manual rotation visibility (`aee23df`) | 20 | `0020_context_inspector_cache.sql` | `CONTEXT_ENGINE_CONTRACT_VERSION = 4` | — |
| 24 | 2026-12-18 | [0053](../../adr/0053-wp07-five-configuration-benchmark.md) | Add five-configuration context benchmark and labelled outcomes (`bd9d885`) | 20 | — | `CONTEXT_ENGINE_CONTRACT_VERSION = 5` | — |
| 25 | 2026-12-18 | [0054](../../adr/0054-wp08-project-knowledge-index.md) | Add project knowledge records, scoped index and retrieval (`a407a59`) | 21 | `0021_project_knowledge.sql` | `KNOWLEDGE_CONTRACT_VERSION = 1` | — |
| 26 | 2026-12-18 | [0055](../../adr/0055-wp08-branch-worktree-scopes.md) | Add branch-worktree index scopes, rebuild integrity and semantic boundary (`d1dfe4b`) | 22 | `0022_knowledge_branch_scopes.sql` | `KNOWLEDGE_CONTRACT_VERSION = 2` | — |
| 27 | 2026-12-18 | [0056](../../adr/0056-wp08-memory-lifecycle.md) | Add memory lifecycle, preference capture, promotion and review flows (`ebf9bb4`) | 23 | `0023_knowledge_memory_lifecycle.sql` | `KNOWLEDGE_CONTRACT_VERSION = 3` | — |
| 28 | 2026-12-18 | [0057](../../adr/0057-wp08-retention-boundary.md) | Add retention purge, project deletion, redacted export and boundary controls (`eb0dcb8`) | 24 | `0024_knowledge_retention_boundary.sql` | `KNOWLEDGE_CONTRACT_VERSION = 4` | — |
| 29 | 2026-12-18 | [0058](../../adr/0058-wp08-telemetry-boundary.md) | Add index/retrieval telemetry boundary, semantic-backend status and fuzz gates (`5fda20b`) | 25 | `0025_knowledge_telemetry.sql` | `KNOWLEDGE_CONTRACT_VERSION = 5` | — |
| 30 | 2026-12-19 | [0065](../../adr/0065-wp09-extension-registry.md) | Add extension manifest validation, install-disabled registry and scoped lazy activation (`68a2b18`) | 26 | `0026_extensions.sql` | `EXTENSION_CONTRACT_VERSION = 1` | — |
| 31 | 2026-12-19 | [0066](../../adr/0066-wp09-lockfile-rollback.md) | Implement lockfile, pins, integrity, updates and rollback slice (`92b54a2`) | 27 | `0027_extension_lockfile.sql` | `EXTENSION_CONTRACT_VERSION = 2` | — |
| 32 | 2026-12-19 | [0067](../../adr/0067-wp09-executable-workers-mcp.md) | Add executable extension workers and MCP integration (`d83a8bc`) | 28 | `0028_extension_workers.sql` | `EXTENSION_CONTRACT_VERSION = 3` | — |
| 33 | 2026-12-19 | [0068](../../adr/0068-wp09-hooks-templates-workflows.md) | Add declarative hooks, agent templates and workflows (`cbf41cc`) | 29 | `0029_extension_hooks_workflows.sql` | `EXTENSION_CONTRACT_VERSION = 4` | — |
| 34 | 2026-12-19 | [0069](../../adr/0069-wp09-provenance-registry-telemetry.md) | Implement compatibility, provenance, registry staging and telemetry boundary (`fe48921`) | 30 | `0030_extension_provenance_telemetry.sql` | `EXTENSION_CONTRACT_VERSION = 5` | — |
| 35 | 2026-12-19 | [0070](../../adr/0070-wp05-wp06-wp07-handover.md) | Adopt canonical-context handover in failover and add cross-package handover evidence (`29f9d6d`) | 30 | — | `QUOTA_FAILOVER_CONTRACT_VERSION = 6`, `CONTEXT_ENGINE_CONTRACT_VERSION = 6` | — |
| 36 | 2026-12-21 | [0088](../../adr/0088-wp09-approval-store-verification.md) | Verify extension approvals against the WP02 approval store (`f4665da`) | 31 | — (`0031_activity_achievements.sql` landed with WP17) | `EXTENSION_CONTRACT_VERSION = 6` | — |
| 37 | 2026-12-21 | [0089](../../adr/0089-wp05-drift-stagnation-detection.md) | Detect checkpoint drift and stagnation (`5b8e6ae`) | 32 | `0032_drift_stagnation.sql` | — | `task_goal_recorded` |
