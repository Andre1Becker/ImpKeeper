# Acceptance tests

[WP14-self-optimization](../WP14-self-optimization.md)

## Acceptance tests

Every row is exercised on recorded fixtures unless labelled build or live; fixture, build and manual evidence stay separate, and nothing here is a result yet.

| Criterion | Observable check |
|---|---|
| Propose and review (project brief, Q104, Q105) | A redundant fixture skill and duplicated project instructions produce versioned proposals with objective, scope, evidence, baseline, diff, risks, regression checks and rollback plan; Suggest writes nothing to target configuration; review, defer, reject and separately authorized reversible adoption work; imported originals stay intact with provenance, license and diff tracked. |
| Regression and rollback (project brief, Q112, [work plan](../../work-plan/adaptive-routing.md)) | An injected regression triggers rollback only for a reversible, pre-authorized change; rollback preserves subsequent user edits and revoked permissions; a conflicting revision contains the affected behavior and asks for review; history matches actual evidence. |
| Evaluation and budget (Q111, Q113) | Proposals are evaluated beyond their source examples with isolated fixtures or synthetic data; a new workload outside the source examples is covered; no historical effect is replayed against a real system; optimizer budget exhaustion stops evaluation and no unauthorized model call is made. |
| Instruction and skill analysis (Q106, Q107, Q108) | Instruction analysis reports duplicates, conflicts, obsolete commands, broken references and unnecessary loading with reviewable diffs; repeated successful workflows yield candidate skills scoped to the project; skill edits cover activation, omissions, overlap, context, success, retries, stale dependencies and security. |
| Security invariants and isolation (project brief, Q115, Q281) | User instructions, security rules and project isolation are unchanged by every proposal path; security-sensitive changes require WP02 approval; canaries from one project never appear in another project's proposals, aggregates or global memory; unverified `experience` records never influence routing; cross-project learning stays off unless explicitly enabled per project. |
| Contracts and evidence | `docs/contracts/optimization-contracts.md`, ADR(s), brief result, migration tests if any and docs-link checks are updated; every claimed check names the executed command or manual review; default CI makes no live provider call. |
