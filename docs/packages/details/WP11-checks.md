# Acceptance tests

[WP11-adaptive-router](../WP11-adaptive-router.md)

## Acceptance tests

Every row is exercised on recorded fixtures with injected history and clocks unless labelled build or live; fixture, build and live evidence stay separate, and nothing here is a result yet.

| Criterion | Observable check |
|---|---|
| Hard filters before scoring ([work plan](../../work-plan/adaptive-routing.md), Q98) | Activation, capability, availability, privacy, authorization, quota and budget exclusions are applied before ranking; excluded routes appear in the explanation with exclusion reasons; a strong score never overrides a pin, unapproved model, privacy restriction or depleted budget. |
| Rule baseline and matched benchmark (project brief, Q97, Q99) | Simple and complex fixture workloads run through the rule baseline; success rate, cost, tokens and duration are compared against the unoptimized baseline; escalation triggers on failed checks, missing capability or complexity and never silently breaks a pin; no universal leaderboard is produced. |
| History, evidence and uncertainty (Q98, Q100, Q101) | Sparse, stale, developing and established history are handled with uncertainty; a provider outage and a correct policy denial are not penalized as model failures; outcomes are verified before learning; unverified records never influence ranking. |
| System 1 assist (Q295) | With consent missing, policy denying or budget exhausted, no System 1 call is made and the rule result is used; ambiguity or outage falls back to rules; per-scope opt-out disables the assist; the suggestion labels whether System 1 contributed and compares against rules on identical workloads. |
| Per-task recommendation (Round 24 Q291–Q294) | One recommended model plus effort appears with a short reason, basis label and Q101 evidence class; ranked alternates carry exclusion reasons; accepting it changes no pin, routing mode, policy, budget or consent; no numeric score or star rating exists. |
| Contracts and evidence | `docs/contracts/adaptive-routing-contracts.md`, ADR(s), brief result, migration tests if any and docs-link checks are updated; every claimed check names the executed command or manual review; default CI makes no live provider call. |
