# ADR 0193 — The effective autonomy level is stored and resolved inside the write boundary

- Status: accepted (standing owner approval)
- Decision scope: WP01/WP02/WP05 beta S4; registry contract 3, orchestrator contract 49, SQLite schema 48
- Amended by beta C1 (2026-12-29): headless `impkeeper file-change preview|apply|revert` CLI caller; no runner tool loop, product API or UI caller.

## Context

Profiles store an autonomy level (Q308) that nothing read. [ADR 0183](0183-wp05-file-change-authority.md) let the library host declare the profile of a file change. [Round 25](../round-25-decisions.md) Q309 asks for persistent, audited overrides per project or agent profile, Q310 names the invariants no level changes, and Q311 asks that changes reach running tasks.

## Decision

- Precedence: project override, then agent profile override, then the profile's level, then `autonomous` for an id without a project record. The narrower scope wins in both directions.
- Overrides live in their own table. Profile records keep their creation value, so setup manifests and profile copies stay comparable.
- `apply_file_change` and `revert_file_change` resolve the level from the state database at each call and take no profile argument, so a caller cannot widen it. An unreadable level refuses.
- One host CLI command sets and clears overrides, writes nothing without `--confirm` and audits the previous value.
- The read-only report read keeps `Observer`: every level allows `R0Observe`.

## Consequences

- A changed override, tighter or looser, counts from the next file change of any task. A write already past the check is not stopped.
- A tightened level also refuses the revert write.
- Ids without a project record are `autonomous` and cannot be overridden.
- `--confirm` is not the Q50 high-assurance proof of Q309; a remote change route would need it.
- File changes still have no production caller.

## Alternatives rejected

- Keeping the host argument and taking the narrower of both: the stored level could not loosen, and two sources of authority remain.
- Updating `agent_profiles.autonomy_level` in place: loses the creation value and has no project scope.
