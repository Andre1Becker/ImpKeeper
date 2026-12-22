# WP14 — Self-optimization

- Status: planned — brief drafted 2026-12-22; no slice started. Open remainder: proposals, regression detection and rollback; Suggest remains the default.
- Dependencies: WP08 knowledge, memory lifecycle and `experience` records (Round 22 Q281, [ADR 0056](../adr/0056-wp08-memory-lifecycle.md)); WP09 skill, plugin, manifest, provenance and local-variant contracts ([ADR 0065](../adr/0065-wp09-extension-registry.md)); WP10 telemetry, trace, evidence classes and Model Performance Registry ([ADR 0086](../adr/0086-adaptive-intelligence-boundary.md)); WP11 runtime ranking and matched-workload comparison; WP02 project policy, approvals and grants; WP13 Optimization Center and Decision Inbox presentation (Round 9 Q156, Round 22 Q283). The first slice is fixture-backed and needs no live accounts, providers, paid calls or remote deployment.
- Reviewer: owner for scope and budget; independent security and data-integrity review before adoption, rollback or instruction-analysis slices are accepted.

## Objective and non-goals

Implement the observe → analyze → propose a change → regression-test → adopt or roll back loop from the project brief and [Round 7](../round-7-decisions.md) Q95–Q115: generate versioned proposals with objective, scope, evidence, baseline, diff, revisions, risks, anticipated benefit, regression checks, approval history and rollback plan (Q104); offer Disabled, Observe, Suggest (default), Test, Apply low-risk and Custom modes where persistent instructions, global memory, skill behavior, model activation, finances, isolation, credentials, permissions and external providers never qualify for automatic application (Q105); analyze project instructions for duplicates, conflicts, obsolete commands, broken references, misplaced procedures and unnecessary loading (Q106); derive candidate skills from repeated successful workflows and propose edits to owned skills while preserving imported originals and tracking local variants with source, revision, license and diff (Q107, Q108); flag knowledge duplicates, conflicts, stale facts, weak provenance and broken references (Q109); select reliable, economical tools from observed outcomes (Q110); evaluate beyond the originating task with isolated fixtures or approved datasets and never replay historical effects against real systems (Q111); automatically roll back only reversible, pre-authorized changes on significant regression while preserving later user edits and revoked rights (Q112); bound optimizer cost, tokens, CPU, memory, storage, concurrency, duration, models, windows, frequency and minimum benefit (Q113). Never alter user instructions, security rules or project isolation; require approval for security-sensitive changes; keep project knowledge out of global memory; prioritize quality over token savings.

Non-goals: no telemetry storage or registry ownership (WP10); no runtime route selection or escalation (WP11); no extension installation, registry download or permission-model mechanics (WP09); no dashboard UI (WP13, including the Optimization Center of Q114); no automatic structural changes without a recorded proposal; no change to user instructions, security policy or project isolation; no cross-project learning or aggregates unless explicitly enabled per project (Q115); no live provider accounts, credentials, paid calls, schedules, background monitors or remote deployment.

## Scope

Allowed files and tools before parallel work:

- A new versioned contract `docs/contracts/optimization-contracts.md` recording, before parallel work: the proposal record and version history, diff format per target (instructions, skills, memory/knowledge, routing settings, context strategy, tool selection, subagent workflows), evidence and baseline references, regression-check definitions, adoption/test/defer/reject/disable/rollback transitions, optimizer budget and window rules, conflict containment and approval bindings.
- Rust workspace changes for proposal generation, evaluation and rollback over WP10 evidence and WP08/WP09 stores; any new crate or SQLite migration is recorded in an ADR before implementation.
- Recorded fixtures with synthetic projects, identifying canaries, redundant skills, regressions and isolated evaluation data; CLI fixture scenario and CI workflow wiring; documentation and ADR updates where a decision lands.
- Edits to this brief, [`docs/packages/README.md`](README.md), the roadmap, work plan and new ADR(s).
- Tools: local Rust/SQLite/Git toolchain, local fixtures, injected clocks, disposable databases, secret-scan and license checks. No live accounts, credentials, paid calls, runtime network egress, external model calls without separately authorized budget, schedules or background monitors.

Scope items, each budgeted separately:

1. **Fixture-backed proposal contract, version history and Suggest flow (first slice).** Deliver `docs/contracts/optimization-contracts.md`, a durable versioned proposal record and a Suggest-mode flow that analyzes a redundant fixture skill and a project instruction set and produces reviewable diffs with evidence, baseline, risks and rollback plan. Suggest writes nothing to target configuration; review, defer and reject work; activation requires explicit approval.
2. **Quality and cost comparison on isolated evaluation.** Evaluate proposals beyond their source examples on isolated fixtures or synthetic data: correctness, quality, security, privacy, net efficiency, reliability, latency, compatibility and recovery, comparing validated success, time and total resources including retries and optimization overhead; enforce the optimizer budget and stop evaluation at exhaustion.
3. **Controlled adoption, regression detection and rollback.** Approve, defer, reject, test, disable and roll back within policy; inject a regression and verify automatic rollback only for reversible, pre-authorized changes; rollback preserves later user edits and revoked permissions; conflicting revisions contain the affected behavior and request review.
4. **Targets beyond skills.** Analyze project instructions (Q106), knowledge and memory entries (Q109), tool selection (Q110), routing priorities and context strategy contributions, and subagent workflows; propose only; preserve imported originals and keep project knowledge out of global memory.
5. **Invariants, approvals and boundaries.** Verify user instructions, security rules and project isolation are never altered; security-sensitive changes require a WP02 approval; project canaries never cross projects or reach global memory; unverified `experience` records never influence routing; cross-project learning stays off by default.

## Acceptance tests

Every row is exercised on recorded fixtures unless labelled build or live; fixture, build and manual evidence stay separate, and nothing here is a result yet.

| Criterion | Observable check |
|---|---|
| Propose and review (project brief, Q104, Q105) | A redundant fixture skill and duplicated project instructions produce versioned proposals with objective, scope, evidence, baseline, diff, risks, regression checks and rollback plan; Suggest writes nothing to target configuration; review, defer, reject and separately authorized reversible adoption work; imported originals stay intact with provenance, license and diff tracked. |
| Regression and rollback (project brief, Q112, [work plan](../work-plan/adaptive-routing.md)) | An injected regression triggers rollback only for a reversible, pre-authorized change; rollback preserves subsequent user edits and revoked permissions; a conflicting revision contains the affected behavior and asks for review; history matches actual evidence. |
| Evaluation and budget (Q111, Q113) | Proposals are evaluated beyond their source examples with isolated fixtures or synthetic data; a new workload outside the source examples is covered; no historical effect is replayed against a real system; optimizer budget exhaustion stops evaluation and no unauthorized model call is made. |
| Instruction and skill analysis (Q106, Q107, Q108) | Instruction analysis reports duplicates, conflicts, obsolete commands, broken references and unnecessary loading with reviewable diffs; repeated successful workflows yield candidate skills scoped to the project; skill edits cover activation, omissions, overlap, context, success, retries, stale dependencies and security. |
| Security invariants and isolation (project brief, Q115, Q281) | User instructions, security rules and project isolation are unchanged by every proposal path; security-sensitive changes require WP02 approval; canaries from one project never appear in another project's proposals, aggregates or global memory; unverified `experience` records never influence routing; cross-project learning stays off unless explicitly enabled per project. |
| Contracts and evidence | `docs/contracts/optimization-contracts.md`, ADR(s), brief result, migration tests if any and docs-link checks are updated; every claimed check names the executed command or manual review; default CI makes no live provider call. |

## Budget

- First slice (fixture-backed proposal contract, version history and Suggest flow): proposed cap 8 agent-hours, €0 external spend, local fixtures and pinned package downloads only. Stop for owner review at the cap or if external access, credentials, spending, remote deployment or a new mandatory runtime dependency would be needed.
- Later slices are budgeted separately before work starts; record actual wall-clock time, token use if the runtime exposes it (otherwise say so, do not estimate), cost and untested checks with each Result.
- No slice is authorized by this brief alone before its scope and budget are recorded in the brief.

## Result

Not started; brief drafted only. No code, test or contract change exists yet.
