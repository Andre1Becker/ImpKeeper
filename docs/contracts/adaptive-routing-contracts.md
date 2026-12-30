# Adaptive routing contracts

| Field | Value |
|---|---|
| Contract constant | `ADAPTIVE_ROUTING_CONTRACT_VERSION = 2` |
| Rule baseline version | `RULE_BASELINE_VERSION = 1` |
| Empirical scoring version | `EMPIRICAL_SCORING_VERSION = 1` |
| Escalation policy version | `ESCALATION_POLICY_VERSION = 1` |
| Matched comparison version | `MATCHED_COMPARISON_VERSION = 1` |
| SQLite schema | 51 unchanged, no migration, no new table |
| Owner | [WP11 adaptive router](../packages/WP11-adaptive-router.md) |
| Latest change | version 2, 2026-12-30, under the standing owner approval for beta D10: empirical ranking over the WP10 Model Performance Registry with evidence classes, uncertainty and cold-start fallback, escalation and effort-reduction decision record, matched strategy comparison and disabling of losing strategies ([ADR 0209](../adr/0209-wp11-empirical-ranking-escalation.md)); implemented `0c968e5`, accepted with fixture evidence 2026-12-30, implementation CI run 52796095339; acceptance commit `83ad09e` CI run 52799635021 passed on all four jobs (commit-policy, checks, ui, desktop); [slice evidence](../packages/evidence/WP11/records-02.md#result-accepted-with-fixture-evidence) |
| Version history | version 2 (2026-12-30) adds empirical ranking, uncertainty, escalation and effort reduction and matched comparison ([ADR 0209](../adr/0209-wp11-empirical-ranking-escalation.md)); version 1 (2026-12-30) added the deterministic rule baseline ([ADR 0208](../adr/0208-wp11-deterministic-rule-route-ranking.md)). Recorded inline here, this contract has no changelog file |

## Scope

The WP11 adaptive router recommendation over the eligible routes that the WP06 quota/failover eligibility result already accepted: the versioned deterministic rule baseline, empirical ranking over WP10 Model Performance Registry records per workload class with evidence classes, sparse and stale handling, uncertainty and cold-start fallback, the Q99 escalation and effort-reduction decision record, and the matched comparison of the rules and empirical strategies that disables a losing strategy per workload class. No storage row, event, provider call or network access exists in this contract; every record is computed, validated and printed in memory.

Out of this version: the per-task composer recommendation and its UI (D11/U6), System 1 assistance (Q295), durable strategy state or recommendation rows, the matched benchmark against a frozen baseline (D8 freeze stays open), quota/budget/failover enforcement itself, calibration of thresholds against live outcomes and live evidence.

## Ranking input and output

Input is one `rank_routes(candidates, requirements, workload_class)` call (rules only) or one `rank_routes_with_history(candidates, requirements, workload_class, history, captured_at, strategy_enabled)` call with at most `MAX_ADAPTIVE_ROUTES = 64` fixture candidates (`RouteCandidate` of the [quota/failover contract](quota-failover-contracts.md#route-modes-project-policy-pin-consent-and-billing)), the resolved `RouteRequirements` of the same contract, an optional workload class (`None` becomes the placeholder `unknown`), an optional validated WP10 `PerformanceRegistry` snapshot, an injected `captured_at` clock and the per-class matched-comparison gate `strategy_enabled`. More than 64 candidates, an invalid workload class, an invalid registry snapshot or a negative clock fail closed with `adaptive_routing_record`; candidates are never silently truncated.

The ranking calls the unchanged WP06 `evaluate_routes` first, so activation, pin, consent, policy, disclosure, capability, availability, breaker, persistent-fault, paid-fallback, budget and quota exclusions are applied before any ranking rule and are never overridden by one, neither by a strong empirical score. Each excluded route keeps its WP06 fixed exclusion label in the WP06 fixed order and is returned separately; only eligible routes are ranked.

Output is one `AdaptiveRouteRecommendation` record (see [Explanation record](#explanation-record)). No provider client, transport, network or model-call reference exists in the ranking, escalation or fixture module (proven by a source-scan test, not by a counted transport), so a ranking, escalation or comparison call makes zero provider requests by construction.

## Deterministic rule baseline (version 1)

`RULE_BASELINE_VERSION = 1`. Eligible routes are ordered ascending by the mode rule of the WP06 evaluator, then by the Q26 capacity order, then by canonical route identity; no randomness, wall-clock time or history input takes part.

| Route mode | Rule key (ascending) |
|---|---|
| `automatic` | quota `quota_stage` rank (`normal`, `prepare_alternatives`, `prepare_checkpoint`, `move_new_work`, `exhausted`), higher `quality_tier`, lower `cost_micros` |
| `quality`, `balanced` | higher `quality_tier`, lower `cost_micros` |
| `economy` | lower `cost_micros`, higher `quality_tier` |
| `subscription_first` | `subscription` routes first, higher `quality_tier`, lower `cost_micros` |
| `local_first` | non-`external` routes first, higher `quality_tier`, lower `cost_micros` |
| `manual`, `pinned` | lower `cost_micros` |

Equal rule keys are refined in this fixed order: Q26 capacity order (`subscription`, then `local`, then `paid_api`, see [Cold-start fallback](#cold-start-fallback)), then canonical route identity `(provider, account_id, model, model_version, effort, route_class)` with string comparison (an absent effort sorts before any effort). Ranks are contiguous from 1 in the `ranked` array and `recommended` repeats the rank-1 entry; the same candidate set in any input order therefore yields an identical record.

Pins and user preference order are never displaced: `pinned` mode without a configured pin or with a mismatched provider/model is excluded by WP06 (`pin_required`, `pinned_mismatch`), `manual` mode admits only manually selected candidates, and no ranking rule can move an excluded route back into `ranked`.

## Empirical ranking (version 1)

`EMPIRICAL_SCORING_VERSION = 1`. This section applies only to `rank_routes_with_history`; `rank_routes` is the unchanged rule baseline and cold-start path.

**Evidence source.** The only history input is a validated WP10 Model Performance Registry snapshot ([telemetry contract](telemetry-contracts.md), `PerformanceRegistry` of `impkeeper-core::performance_registry`) with workload-class records, counts, success rate, Wilson uncertainty bounds, Q101 evidence class and the version/configuration context fields `template_version`, `provider`, `model`, `effort` and `route_mode`. The registry is read-only: nothing here writes, and no component both selects and persists (ADR 0086, ADR 0204).

**Record matching and configuration context.** An eligible route matches at most one registry record. A record matches when its `workload_class` equals the requested workload class and its measured `provider`, `model`, `effort` and `route_mode` equal the route's provider, model, effort (an absent route effort matches an `unknown` record effort) and the request route mode. `template_version` is part of the record identity: when several records match one route (different template versions), the deterministic pick is strongest evidence class, then most samples, then lexicographically smallest `template_version` (an `unknown` template version sorts as the empty string). A record from another workload class, another route mode, another effort or another model never matches; configuration-context mismatch yields no evidence for that route.

**Staleness and the injected clock.** `captured_at` is the caller's injected clock and no wall-clock time is read. A matched record is `stale` when its registry `evidence_class` is `stale` or when `captured_at - registry.captured_at > MAX_PERFORMANCE_STALE_AGE_SECONDS` (2_592_000 seconds, 30 days; the whole snapshot aged past the WP10 stale age). A stale record is reported in the empirical report but is never `used` and never changes the ranking. Sparse and stale data therefore stay at the rule ordering.

**Evidence thresholds.** Q101 classes are never merged: `unknown` (0 samples), `preliminary` (1–4 samples, below `MIN_PERFORMANCE_EVIDENCE_SAMPLES = 5`), `developing` (5–19), `established` (at least `DEVELOPING_EVIDENCE_SAMPLES = 20`) and `stale`. Only `developing` and `established` records are usable; `preliminary`, `stale` and `unknown` records never rank a route above the rule baseline. Below-threshold samples never promote a route.

**Ranking.** With `strategy_enabled = true`:
- If at least one eligible route has a usable record, usable routes rank before non-usable routes; usable routes are ordered descending by Wilson 95 % lower bound percent (`success_rate_lower_percent`), then descending by `success_rate_percent`, then descending by `samples`, then by the unchanged rule key; non-usable routes follow in unchanged rule-key order. Basis is `history_based` when every eligible route is usable, otherwise `mixed`; `evidence_class` is the weakest class among the used records (`developing` when any used record is `developing`, else `established`).
- If no eligible route has a usable record, the ordering is exactly the rule baseline in rule-key order and the basis is `rule_based`; `evidence_class` is the strongest observed class among the matched records (`preliminary` for sparse data, `stale` for stale data, else `unknown`).

With `strategy_enabled = false` the ordering is the rule baseline and the basis is `rule_based`; `evidence_class` is the strongest observed class among the matched records (`developing`/`established` when usable records exist but the strategy is disabled, else the fallback class above). The matched comparison owns that gate (see [Matched comparison](#matched-comparison-and-disabling-a-losing-strategy)).

**Cold start.** With no registry snapshot, an empty registry, no matching record for the workload class or only `unknown` entries, the ranking equals the D9 rule baseline record and the basis is `rule_based` with evidence class `unknown`. The Q26 capacity order remains the final rule tie-break (`subscription`, `local`, `paid_api`).

**Uncertainty and calibration safety.** Uncertainty is the WP10 Wilson 95 % interval in integer arithmetic; `unknown` values stay `null` in every record and are never rendered as `0` (`unknown` never means a zero success rate). Per-class calibration (`calibrated`, `miscalibrated`, `unknown`) is reported in the empirical report only and is never a gate, a filter or a ranking key (ADR 0086, Q282); route ranking never reads calibration status.

**Hard invariants.** Pins, unapproved models, privacy or disclosure restrictions and depleted budgets are WP06 exclusions applied before any evidence is read; a strong empirical score can never move an excluded route into `ranked`, displace a pin or override consent, policy, disclosure, quota or budget. The empirical path passes the same candidate list and requirements through `evaluate_routes` unchanged.

## Empirical report

`EmpiricalRankingReport` (fixed validation label `adaptive_empirical_report`) is the read-only evidence report of one empirical ranking call over the eligible routes. Exact keys (unknown keys refused by `deny_unknown_fields` and by the validator):

| Key | Content |
|---|---|
| `contract_version` | `2` |
| `empirical_version` | `1` |
| `workload_class` | bounded workload-class token of the call |
| `captured_at` | injected clock of the call, `>= 0` |
| `strategy_enabled` | the matched-comparison gate passed to the call |
| `strategy` | `applied`, `fallback_disabled`, `fallback_sparse`, `fallback_stale` or `fallback_no_history` |
| `evidence_class` | strongest observed Q101 class among the route entries (`established` > `developing` > `preliminary` > `stale` > `unknown`) |
| `routes` | entries for the eligible routes, at most `MAX_ADAPTIVE_ROUTES`, sorted ascending by `(provider, account_id, model, model_version, effort, route_class, route_mode)` |

Per-route entry exact keys: `provider`, `account_id`, `model`, `model_version`, `effort` (`null` absent), `route_class` (`official`/`experimental`), `route_mode` (fixed WP06 mode label), `template_version` (`null` when the matched record's template version is `unknown` or no record matched; bounded token up to 128 characters, aligned with the WP10 registry bound), `samples`, `successes`, `failures`, `cancelled`, `retries`, `success_rate_percent` (`null` when `unknown`), `success_rate_lower_percent` (`null` when `unknown`), `success_rate_upper_percent` (`null` when `unknown`), `calibration` (`calibrated`/`miscalibrated`/`unknown`, the workload-class calibration row status or `unknown` when absent), `evidence_class`, `used`. The report route identity is the six-field WP06/D9 route identity `(provider, account_id, model, model_version, effort, route_class)` plus the request `route_mode`: two eligible routes of one provider, model, effort and route mode that differ only by account, model version or route class are distinct entries, so a valid D9 candidate set never collapses into a duplicate report identity.

Validation order: shape and exact keys; `contract_version = 2` and `empirical_version = 1`; bounded `workload_class` token; `captured_at >= 0`; at most 64 route entries; per entry bounded identity tokens (`provider` 1..=64, `account_id`/`model` 1..=128, `model_version`/`effort` 1..=64 from `[A-Za-z0-9_.:-]`, `route_class` in `official`/`experimental`, `template_version` up to 128 characters), fixed `route_mode` label, unique seven-field identity in strict ascending identity order, `successes + failures + cancelled = samples`, `successes <= samples`, `preliminary` only below 5 samples, `developing` in 5–19, `established` at 20 or more, `stale` for any `samples >= 1` and `unknown` only for `samples = 0`; a zero-sample entry carries `null` rate and `null` bounds and `calibration = unknown`; a non-zero-sample entry carries `success_rate_percent = floor(successes * 100 / samples)` and the Wilson 95 % bounds with `lower <= rate <= upper`; `used = true` only for `developing`/`established` entries and only when `strategy_enabled = true` and `strategy = applied`; `strategy` and `evidence_class` re-derived from the entries and `strategy_enabled`: any usable entry yields `applied` when enabled and `fallback_disabled` when disabled, else `fallback_sparse` when any `preliminary` entry exists, else `fallback_stale` when any `stale` entry exists, else `fallback_no_history`; `strategy = applied` requires at least one `used` entry. The report carries no prompt, goal, output or note field.

## Explanation record

`AdaptiveRouteRecommendation` exact keys (unknown keys are refused by `deny_unknown_fields`, and the validator additionally enforces every invariant below under the fixed label `adaptive_routing_record`):

| Key | Content |
|---|---|
| `contract_version` | `2` |
| `rule_baseline_version` | `1` |
| `empirical_version` | `1` |
| `workload_class` | bounded token 1..=128 from `[A-Za-z0-9_.:-]`; `unknown` placeholder until a recorded Q97 class exists |
| `basis` | `rule_based`, `history_based` or `mixed` |
| `evidence_class` | Q101 vocabulary `unknown`, `preliminary`, `developing`, `established`, `stale` |
| `route_mode` | one of the eight WP06 `RouteMode` labels |
| `outcome` | `recommended` or `no_candidate` |
| `recommended` | `null` for `no_candidate`, otherwise equal to `ranked[0]` |
| `ranked` | eligible routes in rank order, at most 64 entries |
| `excluded` | excluded routes sorted ascending by identity, at most 64 entries |

| Record | Exact keys |
|---|---|
| ranked route | `rank`, `provider`, `account_id`, `model`, `model_version`, `effort` (`null` absent), `route_class`, `quality_tier`, `cost_micros`, `subscription`, `external`, `capacity_order`, `quota_stage`, `context_tokens` |
| excluded route | `provider`, `account_id`, `model`, `model_version`, `effort` (`null` absent), `route_class`, `reasons` |

Validation order: JSON shape and exact keys; `contract_version = 2`, `rule_baseline_version = 1` and `empirical_version = 1`; `route_mode` in the fixed list; basis/evidence/outcome relation — `history_based` and `mixed` require `evidence_class` `developing` or `established` and a `recommended` outcome, `no_candidate` requires `basis = rule_based` and `evidence_class = unknown`, `rule_based` with a `recommended` outcome accepts any of the five evidence classes; bounded six-field identity tokens for ranked and excluded entries (`provider` 1..=64, `account_id`/`model`/`workload_class` 1..=128, `model_version`/`effort` 1..=64 characters from `[A-Za-z0-9_.:-]`, aligned with the WP06 route token rule), `route_class` in `official`/`experimental` on both lists, `capacity_order` in `subscription`/`local`/`paid_api`, `quota_stage` in the five fixed stage labels; `ranked` ranks contiguous `1..=n`, at most `MAX_ADAPTIVE_ROUTES = 64` entries per list, `outcome = recommended` exactly when `recommended` is `Some` and `ranked[0]`, `outcome = no_candidate` exactly when both are absent/empty, at most one distinct six-field identity per list; `excluded` identities disjoint from `ranked`, non-empty unique `reasons` from the fixed 17-label list in fixed order; `excluded` sorted ascending by the six-field identity. A record carries no note, prompt, goal, output or reasoning field, so no free-text canary can enter it; an injected unknown key fails closed. Validation limit: the record does not carry per-route evidence, so the `history_based`/`mixed` coverage of individual routes is enforced by the empirical report validation and the ranking function, not by the recommendation record alone.

## Escalation and effort reduction (Q99, version 1)

`ESCALATION_POLICY_VERSION = 1`. Deterministic Q99 decision over one phase, independent of any model call: this package owns the library and decision-record level only; no provider request, handover or task transition is triggered by a decision or preview.

`decide_escalation(phase_class, triggers, current_effort, pinned, handover_required)` returns one `EscalationEffortDecision` (fixed validation label `adaptive_escalation_decision`) with exact keys:

| Key | Content |
|---|---|
| `contract_version` | `2` |
| `escalation_policy_version` | `1` |
| `phase_class` | `routine`, `standard` or `complex` |
| `triggers` | zero or more of `complexity`, `failed_check`, `missing_capability`, unique, in that fixed order |
| `action` | `reduce_effort` (routine without triggers), `keep` (standard/complex without triggers), `escalate` (any trigger) |
| `current_effort` | `null` absent, or one of `minimal`, `low`, `medium`, `high`, `extra_high`, `adaptive` |
| `next_effort` | resulting effort label (`null` when absent); one step up on escalate, one step down on `reduce_effort`, unchanged on `keep`, absent/`adaptive` or at a ceiling |
| `effort_changed` | true exactly when `next_effort` differs from `current_effort` |
| `basis` | `rule_based` (the Q99 escalation policy); history-driven escalation stays open |
| `pinned` | whether the route is pinned |
| `pin_preserved` | always `true`: a decision never breaks or replaces a pin; validation refuses `false` |
| `handover_required` | whether the phase boundary requires a handover |
| `handover_cost_charged` | equal to `handover_required`: a required handover charges its cost into the decision |
| `continuity_risk` | `high` when a handover is required and `failed_check` is triggered, `medium` when a handover is required or `failed_check` is triggered, otherwise `low` |

Effort steps use the fixed ordered vocabulary `minimal < low < medium < high < extra_high`; `adaptive` and an absent effort are never reordered. Validation re-derives `action` from `triggers` and `phase_class`, the effort step from `action`/`current_effort`, `handover_cost_charged` and `continuity_risk` fail-closed; an unknown key, wrong version, misordered or duplicate trigger, refused pin preservation or inconsistent effort step fails with `adaptive_escalation_decision`.

## Matched comparison and disabling a losing strategy

`MATCHED_COMPARISON_VERSION = 1`. One comparison covers exactly one workload class (no cross-class aggregate, no universal leaderboard; Q97). Input is one `compare_matched_strategies(workload_class, observations, evidence_class)` call over at most `MAX_MATCHED_TASKS = 256` matched tasks of the same task set, where each `MatchedObservation` carries a unique bounded `task_id`, the workload class (all observations must equal the compared class, else the call fails closed), a `cold_start` flag and whether the rules strategy and the empirical strategy succeeded on that task. Cold starts are tasks without history, where the empirical strategy falls back to rules and both outcomes must be equal; a divergence on a cold start fails closed.

Output is one `MatchedComparison` (fixed label `adaptive_matched_comparison`) with exact keys:

| Key | Content |
|---|---|
| `contract_version` | `2` |
| `comparison_version` | `1` |
| `workload_class` | the single compared class |
| `matched_tasks` | number of matched tasks |
| `successes` | non-cold-start tasks where both strategies succeeded |
| `failures` | non-cold-start tasks where both strategies failed |
| `divergences` | non-cold-start tasks where exactly one strategy succeeded |
| `cold_starts` | tasks without history (both strategies agree) |
| `rules_successes` | tasks the rules strategy solved |
| `empirical_successes` | tasks the empirical strategy solved |
| `rules_success_percent` | `floor(rules_successes * 100 / matched_tasks)`, `null` when `matched_tasks = 0` |
| `empirical_success_percent` | `floor(empirical_successes * 100 / matched_tasks)`, `null` when `matched_tasks = 0` |
| `evidence_class` | caller-supplied Q101 label of the empirical input evidence for the class, stored as passed (the comparison function validates it only as one of the five Q101 classes and does not derive it from the observations) |
| `verdict` | `empirical_better`, `rules_better`, `tie` or `insufficient` |
| `empirical_strategy` | `enabled` (evidence of a win), `disabled_losing_rules` (empirical lost to rules) or `rules_baseline` (tie or insufficient matched evidence) |

Decision rule: with fewer than `MIN_MATCHED_COMPARISON_TASKS = 5` non-cold-start matched tasks the verdict is `insufficient`; otherwise `empirical_better` when `empirical_successes > rules_successes`, `rules_better` when `empirical_successes < rules_successes`, else `tie`. A strategy that loses on matched evidence is disabled for that workload class (`disabled_losing_rules`, falls back to the rule baseline); a winner is `enabled`; a tie or insufficient evidence keeps the rule baseline (`rules_baseline`, empirical not enabled). The resulting gate is the `strategy_enabled` input of `rank_routes_with_history` for that class. No durable strategy state is stored in version 2: the caller passes the gate per call, and durable dedup/state stays with a later slice (Round 24 Q290 forbids a new rating store).

Validation: shape and exact keys; versions; single bounded `workload_class`; `evidence_class` is one of the five Q101 classes (caller-supplied label, never re-derived from the observations); `successes + failures + divergences + cold_starts = matched_tasks`; `rules_successes + empirical_successes` equals `2 * successes + divergences` plus twice the number of successful cold starts (an even extra of at most `2 * cold_starts`); both success counts at most `matched_tasks`; both percentages derived from the counts and `null` only when `matched_tasks = 0`; verdict re-derived from non-cold-start count and the success counts; `empirical_strategy` derived from the verdict (`empirical_better` → `enabled`, `rules_better` → `disabled_losing_rules`, else `rules_baseline`); unknown key, wrong version, mixed workload classes or an inconsistent count fails with `adaptive_matched_comparison`.

## Exclusion reasons and the no-candidate result

Exclusion labels are the fixed 17-label vocabulary and fixed order of the [quota/failover contract](quota-failover-contracts.md#route-modes-project-policy-pin-consent-and-billing) (`FIXED_EXCLUSION_REASONS` in `impkeeper-core::quota`); this contract invents no parallel meaning. `excluded` entries carry the six-field candidate identity (`provider`, `account_id`, `model`, `model_version`, `effort`, `route_class`, the same identity as a ranked route) and the non-empty `reasons` list in that fixed order.

When no candidate is eligible the call returns `outcome = "no_candidate"` with `recommended = null`, `ranked = []`, every candidate in `excluded` with at least one reason, `basis = rule_based` and `evidence_class = unknown`: no panic, no default route and no substitution. A candidate may not appear in both `ranked` and `excluded`.

## Cross-package integration

| Package contract | Current version | Integrating version | Integrating modules |
|---|---|---|---|
| [Quota, budget and controlled-failover](quota-failover-contracts.md) | `QUOTA_FAILOVER_CONTRACT_VERSION = 9` (unchanged) | v1, v2 | `impkeeper-providers::adaptive_router` consumes `evaluate_routes`, `evaluate_quota`, `RouteCandidate` and `RouteRequirements` unchanged; exclusion labels come from `impkeeper-core::quota::FIXED_EXCLUSION_REASONS`; `RouteMode` and `ThresholdStage` labels come from the same contract |
| [Provider](provider-contracts.md) | `PROVIDER_CONTRACT_VERSION = 8` (unchanged) | v1, v2 (read-only vocabulary only) | the ranked and excluded route `route_class` labels `official`/`experimental` reuse the provider contract route class; the `provider` labels reuse `ProviderKind`; the effort labels of the escalation decision reuse the provider effort vocabulary (`minimal`, `low`, `medium`, `high`, `extra_high`, `adaptive`); no provider client, credential or route call is made |
| [Foundation](foundation-contracts.md) | `ADAPTIVE_ROUTING_CONTRACT_VERSION = 2` | v2 | record types and validation in `impkeeper-core::adaptive_routing`; evidence classes are `impkeeper-core::performance_registry::EvidenceClass`, Wilson bounds `wilson_interval_percent` and calibration `CalibrationStatus` of the same module |
| [Telemetry](telemetry-contracts.md) | `TELEMETRY_CONTRACT_VERSION = 9` (unchanged) | v2 (read-only input) | the validated WP10 `PerformanceRegistry` snapshot is the only history input; Q101 evidence-class vocabulary shared with the registry; no registry row is written and no component both selects and persists |

Facts only this contract owns: the `adaptive_routing_record`, `adaptive_empirical_report`, `adaptive_escalation_decision` and `adaptive_matched_comparison` validation labels, `MAX_ADAPTIVE_ROUTES = 64`, `MAX_MATCHED_TASKS = 256`, `MIN_MATCHED_COMPARISON_TASKS = 5`, `EMPIRICAL_SCORING_VERSION`, `ESCALATION_POLICY_VERSION`, `MATCHED_COMPARISON_VERSION`, the `rule_based`/`history_based`/`mixed` basis vocabulary, the `recommended`/`no_candidate` outcome labels, the `capacity_order` labels, the escalation trigger/action/continuity vocabulary and the strategy verdict/state vocabulary. The read-only CLI fixture `impkeeper adaptive-routing-fixture` (registered in CI) exercises matched simple and complex workloads, empirical ranking, escalation and matched comparison; it opens no database, makes no provider request and spends nothing. No upgrade default exists because no schema or stored row changes.

## Carried forward

- Workload-class vocabulary (Q97) and the per-task composer recommendation with rationale and effort, consumed by WP12/WP13 (D11/U6).
- System 1 assistance eligibility, consent, policy, budget gate and opt-out (later slice, Q295).
- Matched benchmark of the rule and empirical strategies against a frozen baseline for success rate, cost, tokens and duration (D8 freeze stays open).
- Durable per-class strategy state, recommendation rows, events or API bindings (no stored shape exists in version 2).
- History-driven escalation and effort evidence beyond the Q99 policy, orchestrator task/checkpoint boundary wiring, calibration of thresholds against live outcomes and live evidence.
