# WP11 — Adaptive router

- Status: planned — brief drafted 2026-12-22; no slice started. Open remainder: rule-based baseline, empirical scoring, benchmarks after WP03/WP06/WP07/WP10, Round 24 per-task model recommendation (Q291–Q295).
- Dependencies: WP03 capability registry, model consent, normalized errors and provider routes; WP06 route modes, policy scopes, quota/budget limits, exclusion reasons and selection/explanation record ([ADR 0045](../adr/0045-wp06-failover-integration.md), [ADR 0046](../adr/0046-wp06-route-policy-scopes.md)); WP07 context budget, compression and rotation records; WP10 event/trace contracts and Model Performance Registry with evidence classes and calibration ([ADR 0086](../adr/0086-adaptive-intelligence-boundary.md)); WP05 task execution, checkpoints and session handover; WP12/WP13 composer display of the recommendation (Round 24 Q294). The first slice is fixture-backed and needs no live accounts, providers, paid calls or remote deployment.
- Reviewer: owner for scope and budget; independent review of ranking determinism, evidence handling and the pin/privacy/budget/consent invariants before empirical-scoring slices are accepted.

## Objective and non-goals

Select model, effort, context budget, skills and delegation strategy at runtime from eligible routes and history (Round 22 Q271, [ADR 0086](../adr/0086-adaptive-intelligence-boundary.md)) while respecting pins, user preferences and hard constraints (Round 7 Q98). Filter by activation, capability, availability, privacy, authorization, quota and budget; establish a rule-based baseline before empirical scoring; rank eligible routes with rules, optional System 1 assistance and relevant history; verify outcomes before learning (Q98, Q100); profile comparable workloads instead of a universal leaderboard (Q97); classify evidence as `unknown`, `preliminary`, `developing`, `established` or `stale` (Q101); adjust model strength and effort when evidence justifies it and escalate for complexity, failed checks or missing capability without silently breaking a pin (Q99); prefer quality, then total resources and duration including retries and optimization overhead (Q96). Surface one advisory recommended model plus effort per composed task with reason, ranked alternates, basis label and evidence class (Round 24 Q291–Q295).

Non-goals: quota, budget and failover engine, route-mode enforcement, consent and exclusion evaluation belong to WP03/WP06 (consume their contracts and records); telemetry, trace and registry storage belong to WP10; persistent optimizations, proposals and rollback belong to WP14; UI display belongs to WP12/WP13; no new rating store or comparison score display (Round 24 Q290); no cross-project performance learning unless a project explicitly opts in (Q115); no live provider calls, paid benchmarks or new model activation without the separate authorization in Q100 and Q27.

## Scope

Allowed files and tools before parallel work:

- A new versioned contract `docs/contracts/adaptive-routing-contracts.md` recording, before parallel work: ranking inputs and outputs over the WP06 eligibility result; workload classes (Q97); the deterministic rule baseline; empirical scoring and evidence thresholds (Q98, Q101); cold-start fallback to the Q26 capacity order; escalation and effort-adjustment rules (Q99); the per-task recommendation record (Q291–Q294: recommended model and effort, reason, ranked alternates with exclusion reasons, basis label `rule-based`/`history-based`/`mixed`, evidence class); System 1 assist eligibility, consent, policy, budget gate, per-scope opt-out and rule fallback (Q295); and the matched-workload benchmark format.
- Rust workspace changes in `synapbench-providers` (rule ranking and scoring over the existing selection/explanation contracts), `synapbench-orchestrator` (escalation and continuation at task/checkpoint boundaries) and read-only history access from the WP10 registry; no new storage beyond an ADR-recorded migration if the agreed contract requires it.
- Fixture wiring in `synapbench-cli` with matched simple and complex fixture workloads, synthetic registry history, injected outages and policy denials; CI workflow registration; documentation and ADR updates where a decision lands.
- Edits to this brief, [`docs/packages/README.md`](README.md), the roadmap, work plan and new ADR(s).
- Tools: local Rust/SQLite/Git toolchain, local fixtures, deterministic clock and injected history, secret-scan and license checks. No live accounts, credentials, paid calls, runtime network egress, schedules or background monitors.

Scope items, each budgeted separately:

1. **Fixture-backed contract and rule-based ranking baseline (first slice).** Deliver `docs/contracts/adaptive-routing-contracts.md` and a deterministic rule-only ranking over the WP06 eligibility result: capability, availability, privacy, authorization, quota and budget filters before scoring; pins and user preference order respected; Q26 cold-start fallback; Q36 selection explanation with alternatives and exclusion reasons; matched simple and complex fixture workloads benchmarked for success rate, cost, tokens and duration. No System 1 call and no history scoring in this slice.
2. **Empirical scoring from WP10 history.** Rank over Model Performance Registry records per workload class with evidence classes, sparse/stale handling, version and configuration context and uncertainty; verify a strong score never overrides a pin, unapproved model, privacy restriction or depleted budget.
3. **Escalation and effort adjustment.** Escalate on complexity, failed checks or missing capability and reduce effort for routine phases per Q99, including handover cost and continuity risk; record each decision with its basis.
4. **Optional System 1 assist and matched comparison.** Evaluate rules, System 1 assistance and historical ranking on identical workloads; System 1 runs only when its model is consented, policy-permitted and within budget, can be switched off per scope, labels its contribution and falls back to rules on ambiguity, outage or unavailable service (Q295).
5. **Per-task recommendation record for the composer.** Produce the advisory recommendation consumed by WP12/WP13: one model plus effort, short reason, expandable ranked alternates with exclusion reasons, basis label and Q101 evidence class; never changes a pin, routing mode, policy, budget or consent, and a task starts only on the user's normal action.

## Acceptance tests

Every row is exercised on recorded fixtures with injected history and clocks unless labelled build or live; fixture, build and live evidence stay separate, and nothing here is a result yet.

| Criterion | Observable check |
|---|---|
| Hard filters before scoring ([work plan](../work-plan/adaptive-routing.md), Q98) | Activation, capability, availability, privacy, authorization, quota and budget exclusions are applied before ranking; excluded routes appear in the explanation with exclusion reasons; a strong score never overrides a pin, unapproved model, privacy restriction or depleted budget. |
| Rule baseline and matched benchmark (project brief, Q97, Q99) | Simple and complex fixture workloads run through the rule baseline; success rate, cost, tokens and duration are compared against the unoptimized baseline; escalation triggers on failed checks, missing capability or complexity and never silently breaks a pin; no universal leaderboard is produced. |
| History, evidence and uncertainty (Q98, Q100, Q101) | Sparse, stale, developing and established history are handled with uncertainty; a provider outage and a correct policy denial are not penalized as model failures; outcomes are verified before learning; unverified records never influence ranking. |
| System 1 assist (Q295) | With consent missing, policy denying or budget exhausted, no System 1 call is made and the rule result is used; ambiguity or outage falls back to rules; per-scope opt-out disables the assist; the suggestion labels whether System 1 contributed and compares against rules on identical workloads. |
| Per-task recommendation (Round 24 Q291–Q294) | One recommended model plus effort appears with a short reason, basis label and Q101 evidence class; ranked alternates carry exclusion reasons; accepting it changes no pin, routing mode, policy, budget or consent; no numeric score or star rating exists. |
| Contracts and evidence | `docs/contracts/adaptive-routing-contracts.md`, ADR(s), brief result, migration tests if any and docs-link checks are updated; every claimed check names the executed command or manual review; default CI makes no live provider call. |

## Budget

- First slice (fixture-backed contract and rule-based ranking baseline): proposed cap 8 agent-hours, €0 external spend, local fixtures and pinned package downloads only. Stop for owner review at the cap or if external access, credentials, spending, benchmarks with live providers, remote deployment or a new mandatory runtime dependency would be needed.
- Later slices are budgeted separately before work starts; record actual wall-clock time, token use if the runtime exposes it (otherwise say so, do not estimate), cost and untested checks with each Result.
- No slice is authorized by this brief alone before its scope and budget are recorded in the brief.

## Result

Not started; brief drafted only. No code, test or contract change exists yet.
