# Adaptive routing contracts

| Field | Value |
|---|---|
| Contract constant | `ADAPTIVE_ROUTING_CONTRACT_VERSION = 1` |
| Rule baseline version | `RULE_BASELINE_VERSION = 1` |
| SQLite schema | 51 unchanged, no migration, no new table |
| Owner | [WP11 adaptive router](../packages/WP11-adaptive-router.md) |
| Latest change | version 1, 2026-12-30, under the standing owner approval for beta D9: deterministic rule baseline ([ADR 0207](../adr/0207-wp11-deterministic-rule-route-ranking.md)); implemented `bd08c0f`, accepted with fixture evidence 2026-12-30, implementation CI run 52770624707; acceptance commit `3f69c8c` CI run 52773912864 passed on all four jobs (commit-policy, checks, ui, desktop); [slice evidence](../packages/evidence/WP11/records-01.md#result-accepted-with-fixture-evidence) |
| Version history | version 1 (2026-12-30) is the current and only version; recorded inline here, this contract has no changelog file |

## Scope

The deterministic rule baseline of the WP11 adaptive router: an ordered recommendation over the eligible routes that the WP06 quota/failover eligibility result already accepted. It states the ranking input and output, the versioned rule set and its tie-breaks, the reused exclusion-reason vocabulary, the cold-start fallback, the explanation record shape and the no-candidate result. No storage row, event, provider call or network access exists in this contract; the record is computed, validated and printed in memory.

Out of this version: empirical or history-based scoring, uncertainty, escalation and effort adjustment ([D10](../work-plan/beta-routing.md)), the per-task composer recommendation and its UI (D11/U6), System 1 assistance, the matched benchmark against a frozen baseline (D8 freeze stays open), quota/budget/failover enforcement itself and live evidence.

## Ranking input and output

Input is one `rank_routes(candidates, requirements, workload_class)` call with at most `MAX_ADAPTIVE_ROUTES = 64` fixture candidates (`RouteCandidate` of the [quota/failover contract](quota-failover-contracts.md#route-modes-project-policy-pin-consent-and-billing)), the resolved `RouteRequirements` of the same contract and an optional workload class (`None` becomes the placeholder `unknown`). More than 64 candidates fail closed with `adaptive_routing_record`; candidates are never silently truncated.

The ranking calls the unchanged WP06 `evaluate_routes` first, so activation, pin, consent, policy, disclosure, capability, availability, breaker, persistent-fault, paid-fallback, budget and quota exclusions are applied before any ranking rule and are never overridden by one. Each excluded route keeps its WP06 fixed exclusion label in the WP06 fixed order and is returned separately; only eligible routes are ranked.

Output is one `AdaptiveRouteRecommendation` record (see [Explanation record](#explanation-record)). No provider client, transport, network or model-call reference exists in the ranking module or the fixture (proven by a source-scan test, not by a counted transport), so a ranking call makes zero provider requests by construction.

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

## Exclusion reasons and the no-candidate result

Exclusion labels are the fixed 17-label vocabulary and fixed order of the [quota/failover contract](quota-failover-contracts.md#route-modes-project-policy-pin-consent-and-billing) (`FIXED_EXCLUSION_REASONS` in `impkeeper-core::quota`); this contract invents no parallel meaning. `excluded` entries carry the six-field candidate identity (`provider`, `account_id`, `model`, `model_version`, `effort`, `route_class`, the same identity as a ranked route) and the non-empty `reasons` list in that fixed order.

When no candidate is eligible the call returns `outcome = "no_candidate"` with `recommended = null`, `ranked = []` and every candidate in `excluded` with at least one reason: no panic, no default route and no substitution. A candidate may not appear in both `ranked` and `excluded`.

## Explanation record

`AdaptiveRouteRecommendation` exact keys (unknown keys are refused by `deny_unknown_fields`, and the validator additionally enforces every invariant below under the fixed label `adaptive_routing_record`):

| Key | Content |
|---|---|
| `contract_version` | `1` |
| `rule_baseline_version` | `1` |
| `workload_class` | bounded token 1..=128 from `[A-Za-z0-9_.:-]`; `unknown` placeholder until a recorded Q97 class exists |
| `basis` | `rule_based` at version 1; `history_based` and `mixed` are reserved for later slices and refused here |
| `evidence_class` | Q101 vocabulary `unknown`, `preliminary`, `developing`, `established`, `stale`; version 1 emits only `unknown` because the rule baseline has no outcome samples |
| `route_mode` | one of the eight WP06 `RouteMode` labels |
| `outcome` | `recommended` or `no_candidate` |
| `recommended` | `null` for `no_candidate`, otherwise equal to `ranked[0]` |
| `ranked` | eligible routes in rank order, at most 64 entries |
| `excluded` | excluded routes sorted ascending by identity, at most 64 entries |

| Record | Exact keys |
|---|---|
| ranked route | `rank`, `provider`, `account_id`, `model`, `model_version`, `effort` (`null` absent), `route_class`, `quality_tier`, `cost_micros`, `subscription`, `external`, `capacity_order`, `quota_stage`, `context_tokens` |
| excluded route | `provider`, `account_id`, `model`, `model_version`, `effort` (`null` absent), `route_class`, `reasons` |

Validation order: JSON shape and exact keys; `contract_version = 1` and `rule_baseline_version = 1`; `basis = rule_based`, `evidence_class = unknown` and `route_mode` in the fixed list; bounded six-field identity tokens for ranked and excluded entries (`provider` 1..=64, `account_id`/`model`/`workload_class` 1..=128, `model_version`/`effort` 1..=64 characters from `[A-Za-z0-9_.:-]`, aligned with the WP06 route token rule), `route_class` in `official`/`experimental` on both lists, `capacity_order` in `subscription`/`local`/`paid_api`, `quota_stage` in the five fixed stage labels; `ranked` ranks contiguous `1..=n`, at most `MAX_ADAPTIVE_ROUTES = 64` entries per list, `outcome = recommended` exactly when `recommended` is `Some` and `ranked[0]`, `outcome = no_candidate` exactly when both are absent/empty, at most one distinct six-field identity per list; `excluded` identities disjoint from `ranked`, non-empty unique `reasons` from the fixed 17-label list in fixed order; `excluded` sorted ascending by the six-field identity. A record carries no note, prompt, goal, output or reasoning field, so no free-text canary can enter it; an injected unknown key fails closed.

## Cold-start fallback

The rule baseline is the cold-start path and no history is read in version 1. Its deterministic fallback is the Q26 capacity order, applied to every tie: `subscription` (a subscription route) before `local` (a local provider or a non-external route, the validated-local capacity) before `paid_api` (any other external route). An empty registry, a sparse registry and a full registry therefore rank identically in this version; the WP10 Model Performance Registry is not a ranking input here (D10).

## Cross-package integration

| Package contract | Current version | Integrating version | Integrating modules |
|---|---|---|---|
| [Quota, budget and controlled-failover](quota-failover-contracts.md) | `QUOTA_FAILOVER_CONTRACT_VERSION = 9` (unchanged) | v1 | `impkeeper-providers::adaptive_router` consumes `evaluate_routes`, `evaluate_quota`, `RouteCandidate` and `RouteRequirements`; exclusion labels come from `impkeeper-core::quota::FIXED_EXCLUSION_REASONS`; `RouteMode` and `ThresholdStage` labels come from the same contract |
| [Provider](provider-contracts.md) | `PROVIDER_CONTRACT_VERSION = 8` (unchanged) | v1 (read-only vocabulary only) | the ranked and excluded route `route_class` labels `official`/`experimental` reuse the provider contract route class (`provider_account_routes.route_class`); the `provider` labels reuse `ProviderKind`; no provider client, credential or route call is made |
| [Foundation](foundation-contracts.md) | `ADAPTIVE_ROUTING_CONTRACT_VERSION = 1` | v1 | record types and validation in `impkeeper-core::adaptive_routing`; the `unknown` evidence class is `impkeeper-core::performance_registry::EvidenceClass::Unknown` |
| [Telemetry](telemetry-contracts.md) | `TELEMETRY_CONTRACT_VERSION = 9` (unchanged) | v1 (read-only vocabulary only) | Q101 evidence-class vocabulary shared with the WP10 Model Performance Registry; no registry row is read in version 1 |

Facts only this contract owns: the `adaptive_routing_record` validation label, `MAX_ADAPTIVE_ROUTES = 64`, the `rule_based`/`history_based`/`mixed` basis vocabulary, the `recommended`/`no_candidate` outcome labels and the `capacity_order` labels. The read-only CLI fixture `impkeeper adaptive-routing-fixture` (registered in CI) exercises matched simple and complex workloads; it opens no database, makes no provider request and spends nothing. No upgrade default exists because no schema or stored row changes.

## Carried forward

- Empirical ranking from the WP10 Model Performance Registry, uncertainty, evidence classes other than `unknown`, basis labels `history_based`/`mixed`, escalation and effort adjustment (D10).
- Workload-class vocabulary (Q97) and the per-task composer recommendation with rationale and effort, consumed by WP12/WP13 (D11/U6).
- System 1 assistance eligibility, consent, policy, budget gate and opt-out (later slice, Q295).
- Matched benchmark of the rule baseline against a frozen baseline for success rate, cost, tokens and duration (D8 freeze stays open).
- Any durable recommendation row, event or API binding (no stored shape exists in version 1).
