# ADR 0086 — Keep adaptive intelligence split across WP10, WP11 and WP14

- Status: accepted 2026-12-21 ([Round 22](../round-22-decisions.md) Q271, owner answer "alles empfehlung")
- Decision scope: planning boundary for the proposed "Adaptive Intelligence Engine"; no code, schema or contract change; no live call, spend or schedule
- Related: [ADR 0006](0006-optimization-authority.md), [Round 7](../round-7-decisions.md) Q95–Q115, [architecture extensions brief](../architecture-extensions-brief.md), [gap analysis](../architecture-extensions-gap-analysis.md)

## Context

The owner's architecture extensions brief (2026-12-21) proposes a centralized, evidence-driven optimization component that continuously evaluates model and provider selection, reasoning effort, skill selection, context allocation, delegation and concurrency, execution strategies and retry/termination/escalation decisions, and that supports persistent optimizations with experiments and rollback. Round 7 Q95 and [ADR 0006](0006-optimization-authority.md) already separate runtime selection, learning from verified outcomes and structural optimisation through proposals. The brief's single component would hold both runtime selection authority and write authority over persistent configuration.

## Decision

Keep the ADR 0006 separation; "Adaptive Intelligence Engine" is an umbrella term over three packages:

- **WP10** — evidence: telemetry and the Model Performance Registry as its data product.
- **WP11** — runtime selection of model, effort, context budget, skills and delegation strategy from eligible routes and history.
- **WP14** — persistent optimizations: versioned proposals, controlled experiments, regression checks and rollback, Suggest by default.

No component both selects at runtime and persists a configuration change. Shared interfaces between the three packages are agreed as contracts before parallel work.

## Consequences

- Runtime routing stays revocable per task and cannot silently change defaults; persistent improvements need an approved proposal.
- Two packages plus a shared contract replace one central engine; this costs more contract bookkeeping and delays a single "engine" API.
- Q272 keeps the work in the existing packages (P0 slices before the respective package closure, P1 in the WP10/11/14 briefs, P2 in a post-1.0 Later phase); no new package is opened.
