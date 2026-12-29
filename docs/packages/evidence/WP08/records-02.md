# WP08 · Records 02

[Previous](records-01.md) · [Index](../../WP08-knowledge-memory.md)

## Slice — Experience provenance, verification and source invalidation (beta D1)

Status: recorded under the standing owner approval for beta D1.

### Gap analysis (master `b2ad610`; `kn` = `crates/impkeeper-knowledge/src`, `stor` = `crates/impkeeper-storage/src`, `orc` = `crates/impkeeper-orchestrator/src`)

| Item of the row | State before | Evidence | Gap |
|---|---|---|---|
| Experience record kind and provenance | missing | `kn/model.rs:53` (`MEMORY_KIND_ORDER`, five kinds), `:214-239` (`MemoryKind`), `:274-294` (`KnowledgeRecord`, existing verification/sources), `:267-270` (`KnowledgeSource` path + revision); migration `0023_knowledge_memory_lifecycle.sql:6-13` CHECK accepts only the five kinds; `stor/knowledge.rs:50-69` exact 18-column guard; knowledge contract v5 §Durable records; `stor/knowledge.rs:2410-2433` promotion copies `sources` unchanged. | Add the `experience` kind with a strict Q281 shape (verified solution / failed approach / root cause with Q103 cause and bounded evidence references), project-scoped by default, global only through the existing approval-bound promotion and never carrying project facts (no project source paths). The CHECK constraint forces the next migration `0050_knowledge_experience.sql` (schema 50) rebuilding `knowledge_records` with the three experience columns and extended kind CHECK. |
| Verification | partial (status exists, no experience verification host call) | `kn/model.rs:130-152` (`VerificationStatus`), `:408-423` (`stale_fact` and `unresolved_contradiction` flags), `stor/knowledge.rs:1407-1519` (`save_knowledge_record` accepts a caller-supplied status), `orc/knowledge.rs:28-45` wrappers; `kn/retrieval.rs:726-753` filters only quarantine/global/expiry/sensitivity and `:577-638` scores every record without checking verification. | Add a host-facing experience verification call that sets `verified` or `contradicted` with evidence references, validates fail-closed, is stored/read back and updates the contradiction flag; keep unverified and contradicted experience stored and listable but skip it in retrieval/ranking with explicit counters. |
| Source invalidation | partial (index revisions and flags exist, no experience decay) | `kn/index.rs:118-119` (`content_sha256` + `revision` on index entries), `:567` (`build_project_index`), `kn/model.rs:408-415` (`stale_fact` for `verification = stale`), `stor/knowledge.rs:1649-1712` (`index_project_snapshot` replaces scope entries) and `:1944-1958` (`knowledge_flags`); no code compares a record's `sources[].revision` against the indexed entry revision and no age-based decay exists. | Add explicit `apply_experience_decay(project_id, clock, redactor)` marking verified experience `stale` on a changed/absent referenced source revision (compared with the active scope index entry revision) or when the injected clock passes the record's bounded configurable age; retrieval also skips source-invalid or age-expired verified experience before decay runs; fixtures cover both triggers plus a still-valid positive control. |
| Deletion removes derived access | present in code, no experience fixture | `stor/knowledge.rs:1581-1643` (`delete_knowledge_record` deletes the row, appends the deletion log, closes pending reviews) and `:1906-1940` / `:939-976` (search reads `knowledge_records` fresh; there is no derived record row to go stale); `orc/knowledge.rs:54-70` wrapper. | No storage fix expected; add a non-vacuous fixture: a verified experience returned by search disappears after deletion and no stored row or derived entry reproduces its content/canary. |
| Scope of the honest slice and routing boundary | missing consumer | There is no WP11 adaptive router or scoring module (`crates/impkeeper-orchestrator/src` has no router); WP08's only routing-facing boundary is retrieval/ranking (`kn/retrieval.rs:657-883`). | Prove "never influences routing" at the WP08 retrieval/ranking boundary (unverified/contradicted/stale experience excluded from hits) and name WP11 as the later consumer; no WP11 scoring or D9–D10 work. |

### Objective

Add the `experience` knowledge record kind with a strict Q281 shape (verified solution, failed approach or root cause with a Q103 cause and bounded evidence references), project-scoped by default and promoted globally only through the existing approval-bound path without project facts; add a host-facing verification/contradiction call with evidence references; persist and read back provenance; mark verified experience `stale` on a referenced source revision change or after a configurable bounded age; keep unverified, contradicted and stale experience listable but excluded from retrieval/ranking; and prove deletion removes the record and its derived retrieval access. Fixture-backed.

**Scope decision.** The durable `memory_kind` CHECK in migration `0023` blocks a new kind without migration `0050_knowledge_experience.sql`; the migration also adds the three experience columns in the same `knowledge_records` rebuild. The proven gaps are the kind/shape, the verification call, the decay call plus retrieval guard, and the deletion fixture. No WP11 scoring, no UI, no embedding service.

### Non-goals

Live calls, credentials or paid services; embeddings/vector service; WP11 adaptive scoring or D9–D10; WP14; UI or product API; changing existing memory layers' behaviour; closing WP08 or Gate D.

### Contracts

- [Project knowledge contracts](../../../contracts/project-knowledge-contracts.md) 5 to 6 (`KNOWLEDGE_CONTRACT_VERSION`): `experience` memory kind with `ExperienceOutcome` (`verified_solution`, `failed_approach`, `root_cause`), fixed Q103 `RootCause` token, bounded `experience_max_age_seconds` and required bounded evidence references; migration `0050_knowledge_experience.sql` rebuilding `knowledge_records` to 21 columns (schema 50, no backfill); host calls `resolve_experience_verification` and `apply_experience_decay` with fixed labels; `SearchResponse` skipped-experience counters and experience retrieval rules; `resolve_global_promotion` strips project source facts for experience. Inline version record, no changelog file.
- [Orchestrator contracts](../../../contracts/orchestrator-contracts.md) 51 to 52 (`ORCHESTRATOR_CONTRACT_VERSION`) with [changelog](../../../contracts/changelog/orchestrator-contracts.md) row 52 (`Implementing commit` stays pending): thin wrappers for the two new storage calls and the knowledge cross-package row at version 6.
- Current-state schema literal 49 to 50 in the foundation, provider, security, registry, runner, telemetry and conversation contracts; no new event type; [ADR 0201](../../../adr/0201-wp08-experience-memory.md).

### Allowed files

`crates/impkeeper-knowledge/src/{model.rs,retrieval.rs,lib.rs}`; `crates/impkeeper-storage/src/knowledge.rs`; `crates/impkeeper-orchestrator/src/knowledge.rs`; `crates/impkeeper-core/src/lib.rs`; `migrations/0050_knowledge_experience.sql` and `crates/impkeeper-storage/src/migrations.rs`; `crates/impkeeper-orchestrator/tests/{knowledge_experience.rs,knowledge_index.rs,knowledge_lifecycle.rs,knowledge_retention.rs,knowledge_telemetry.rs,knowledge_fuzz_gates.rs,context_benchmark.rs,extension_registry.rs}` and the other test targets that pin schema 49/applied counts/migration names; `docs/adr/{0201-wp08-experience-memory.md,README.md}`; `docs/contracts/{project-knowledge-contracts.md,orchestrator-contracts.md,changelog/orchestrator-contracts.md,foundation-contracts.md,provider-contracts.md,security-contracts.md,registry-contracts.md,runner-contracts.md,telemetry-contracts.md,conversation-contracts.md}`; `docs/packages/{WP08-knowledge-memory.md,evidence/WP08/records-02.md}`; `docs/work-plan/{beta-routing.md,beta-release-ready.md,context-knowledge.md}`. No UI, runtime, provider or product API file.

### Acceptance checks

- Non-vacuous fixtures: an `experience` record of each shape (verified solution, failed approach, root cause with Q103 cause and evidence references) is stored project-scoped and read back; direct global save is refused and approval-bound promotion creates the global record without project source facts; an unverified experience is kept and listable but excluded from retrieval/ranking while a verified positive control is returned; a source-revision change and a configurable age expiry each mark it `stale` (and retrieval also skips it before decay) and it stops influencing retrieval; a contradiction uses the existing `unresolved_contradiction` flag and resolves on verification; deleting the record removes it and its derived retrieval access.
- Fail-closed validation for the new kind/fields (bounds, unknown outcome/cause, shape mismatches, global without approval, schema guard on schema 49/partial/drifted) and a synthetic canary that never reaches stored bytes/output.
- Existing knowledge/storage/orchestrator tests stay green; focused targets, one full `cargo test --locked --workspace --no-fail-fast` (schema literal moved), `cargo fmt --all --check`, strict clippy, `docs_links`, `scripts/pre-push.sh --base origin/master`.

### Budget

One implementation session (cap 4 agent-hours); fixtures only, no live provider calls, no paid services; one independent review.

### Open / carried forward

| Item | Plan |
|---|---|
| WP11 adaptive router consumer (D9–D10) | Not present; "never influences routing" is proven at the WP08 retrieval/ranking boundary and WP11 is named as the later consumer. |
| Live embedding/ranking evidence (C7) | Owner/live evidence; stays open. |
| WP09 extension integration (D2), WP14, UI/product API, WP15 review, Gate D | Open, not part of D1. |
| Existing memory layers | Verification based on retrieved hits. |
