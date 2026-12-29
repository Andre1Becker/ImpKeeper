# 0195 — Data classes are checked against provider disclosure profiles in the provider clients

- Status: accepted (standing owner approval, 2026-12-18)
- Date: 2026-12-29
- Package: WP02 (with WP03)

## Context

Round 22 Q278 fixes the classes `public`, `internal`, `confidential`, `personal` and `secret`, counts unclassified data as `confidential`, never sends `secret`, and wants class × disclosure profile × project policy checked before every call, pausing instead of weakening. It does not say which profile values carry which class.

## Decision

1. The check sits in the function `ProviderClient` and `DecisionClient` already pass for consent and project constraints, so no call path can skip it. It runs after those constraints: the result is the intersection.
2. Profiles live in the WP03 capability registry, keyed like consent by provider, account, model and version. A missing value is `unknown`.
3. Rule: `public` needs nothing. `internal` needs a source, a source date and training use `none`. `confidential` and `personal` also need a known retention and region. `secret` is refused at every profile.
4. A refused task call blocks the task with `disclosure_<class>_<field>`; `resume` checks again. A refused chat reply ends `failed` with the same label. Failover excludes a target that would be refused (`disclosure_not_allowed`).
5. The project class stays fixed `confidential`. The live smoke command sends a built-in prompt and is `public`. The built-in loopback fixture mode carries a built-in profile.

## Consequences

- The provider route file is unchanged: a profile describes a route model and lives in the registry beside its consent, so it cannot be supplied by the file that selects the route.
- The pause is the existing `blocked` status, not `waiting`: waiting reasons are a fixed set with automatic wake rules, and no timer can supply missing terms.
- Existing registries, route files and `scripts/mvp` live runs keep working only after `disclose`; test fixtures record a loopback profile.
- Every brokered route is paused for project data until an operator records a profile, including routes that already have consent.
- A profile states what the operator sourced; ImpKeeper does not verify it, and it is not bound to the endpoint host.
- A profile with training use other than `none` cannot carry project data at all. Relaxing this needs a new owner decision.

## Alternatives

- A check in each orchestrator call site: a new call path could miss it.
- An operator-chosen maximum class per profile: it would let a route carry data its recorded terms do not support.
