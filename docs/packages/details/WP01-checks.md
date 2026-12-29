# Acceptance tests

[WP01-foundation](../WP01-foundation.md)

## Acceptance tests

Per `docs/work-plan.md`, `docs/agent-harness-project-brief.md` and the round decisions:

- Brief exists from the [template](../README.md) with objective, non-goals, dependencies, allowed files/tools, acceptance tests, budget and reviewer before work starts (Round 10 Q166).
- Build, database migration and event replay are reproducible in CI from a clean checkout (gate A exit; project brief WP01 acceptance).
- Rust workspace/CI confirmed: formatting, lint (`clippy`), type checks, unit and contract tests pass; development, test and production configurations are separated (project brief WP01; decision review carry-forward).
- SQLite migrations run forward on a fresh database and on an existing versioned database, record schema version, and use FTS5 where search is defined; migration/schema check runs in CI (decision review carry-forward; Q15).
- Atomic state-plus-events: interrupt a fixture service after a simulated remote effect succeeds but before local confirmation; after recovery prove a single effect, require reconciliation without blind replay when authoritative read-back is withheld, and verify state and event history agree (work-plan WP00/WP01 orchestration check; [ADR 0002](../../adr/0002-state-and-events.md)). Replay from a saved cursor yields no gaps or duplicates and rejects tampered, cross-project or future cursors (Q16, 2d contract).
- Deterministic time/DST tests exist for the foundation clock interface and no wall-clock sleeps drive them; fixture-provider fault tests are scaffolded at the adapter boundary for WP03/WP04/WP06 reuse (work-plan WP01/WP04/WP06; Q172/Q173).
- CI gate negatives verified: a deliberately failing lint, test, licence check and secret-scan check each block the gate; a live provider call in default CI is rejected; a DCO-signed Conventional Commit is accepted (work-plan WP01 development checks; Q169/Q170).
- Default CI makes no live provider calls; scanned prompts/logs/checkpoints/exports/telemetry contain no synthetic secret canary (Q170/Q174/Q187).
- Public contracts (event schema, migrations/schema versioning, API contract format, test fixtures, CI gate definition) are recorded in the repository and reviewed before parallel WP02+ work (work-plan; project brief working rules).
- New ADRs recorded for any significant trade-off decided in the package; licence/notice/SBOM entries exist for every reused component.
