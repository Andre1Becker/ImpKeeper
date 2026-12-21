# ADR 0087 — Classify data and check it against per-provider disclosure profiles before model calls

- Status: accepted 2026-12-21 ([Round 22](../round-22-decisions.md) Q278, owner answer "alles empfehlung")
- Decision scope: data governance boundary for WP02 policy and the WP03 provider capability registry; planning decision only, no implementation, contract bump or live provider check
- Related: [Round 4](../round-4-decisions.md) Q34, Q51, Q52, [Round 3](../round-3-decisions.md) Q34, [gap analysis](../architecture-extensions-gap-analysis.md)

## Context

Round 4 already isolates projects and offers project privacy policies (Local only, Approved providers, Standard, Restricted, Custom) and Round 3 confines model input to activated models and authorized routes. What was missing was a classification of the data itself and a per-provider statement of how submitted data is handled (region, retention, training use), so that a project policy can be checked against a concrete provider rather than a trust label.

## Decision

- **Data classes**: `public`, `internal`, `confidential`, `personal`, `secret`. Unclassified project data counts as `confidential`; `secret` class data never reaches model input (as today).
- **Disclosure profiles**: every provider route carries a profile in the WP03 capability registry with region/residency, retention, use for training and the source plus date of the statement. Missing information is recorded as `unknown`, never guessed.
- **Enforcement**: WP02 policy evaluates data class × route disclosure profile × project policy (Q34) before every model call, including decision models and subagents, and pauses rather than weakening the policy. Unknown terms block `confidential` and higher data until a sourced profile exists.

## Consequences

- A provider with unknown terms is unusable for confidential project data until its terms are sourced and recorded; routes that are fine for public input remain usable.
- Every model call gains one deterministic policy check; classification of tool results and artifacts must be set somewhere by the runtime, and unclassified content defaults to the conservative class.
- Disclosure profiles are sourced statements, not legal advice; live terms still need the owner's review before Gate E.
