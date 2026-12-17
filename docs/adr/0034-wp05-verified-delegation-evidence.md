# ADR 0034 — Retain verified delegation evidence separately from checkpoint text

- Status: accepted; owner accepted the local fixture implementation on 2026-12-17
- Decision scope: WP05, orchestrator contract 8, SQLite schema 8; checkpoint payload schema remains 1

## Context

A durable slot currently records only an outcome. A live worker's claim and its process-local assignment ID are not stable evidence. A reconciled or pre-migration `verified` slot may not have separately retained evidence at all.

## Decision

Store one host-resolved opaque evidence ID (`NonZeroU32`) per assignment criterion position, keyed by project, task and durable slot. Bound the receipt set at 16 criteria (`MAX_DELEGATION_RECEIPTS`) and reject an empty or over-bound set (`delegation_evidence_count`). Derive the attempt from the immutable slot. Durable root and nested verifiers return `Option<NonZeroU32>` from their own inventory or reject; never use the claim's text as the persisted identifier. Keep existing in-memory verifier and outcome behavior separate. Write the nonempty set and settle the slot atomically under its original fence after the child join. A failed, rejected or stale result cannot leave a partial receipt set. Outcome-only settlement/reconciliation and upgrades do not mint evidence, and their join behavior is unchanged.

An explicit, version-checked checkpoint operation may attach 1–16 distinct same-project/same-task slots (`MAX_CHECKPOINT_DELEGATION_LINKS`) with persisted verified evidence, rejecting `checkpoint_link_count`, `checkpoint_link_duplicate` and `checkpoint_link_unverified` (missing, failed, state-only or out-of-scope). Check slot links inside the same immediate transaction as checkpoint history, the task update, upsert and event. List evidence by criterion position and links by slot ascending, scoped to project/task and exact checkpoint version. Do not copy claims, authority or receipt payloads into checkpoint text or events. Writing evidence alone does not change task version or invalidate sibling fences. All schema-8 storage APIs (`settle_verified_delegation`, receipt readback and both checkpoint-evidence APIs) fail closed with `InvalidInput("delegation_evidence_schema")` before schema 8; outcome-only `settle_delegation` stays usable on schema-7 databases. Checkpoint links describe retained evidence, not fresh authority, and reading them never dispatches, verifies or replays work.

## Consequences

Immutable associations survive reopening and support inspection without reviving a worker callback. Checkpoint writes keep their existing version-bump behavior. Prior verified outcomes remain valid for joins but cannot be attached as evidence without receipts. Evidence-backed reconciliation, competing writes, loop detection, triggers, persistent emergency stop and WP06/WP07 handover remain outside this slice.
