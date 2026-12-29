# ADR 0183 — File changes need a policy allow and impact-budget admission

- Status: accepted (standing owner approval)
- Decision scope: WP05, orchestrator contract 47; SQLite schema unchanged
- Amended by [ADR 0193](0193-wp01-effective-autonomy.md): the file-change calls no longer take a `Profile`; the level is resolved from stored state.
- Amended by beta C1 (2026-12-29): headless `impkeeper file-change preview|apply|revert` CLI caller; no runner tool loop, product API or UI caller.

## Context

[ADR 0182](0182-wp05-reversible-file-changes.md) left the reversible file operations without the per-task impact budget (Q279) and the WP02 policy decision, both preconditions for any caller.

## Decision

- `apply_file_change` and `revert_file_change` take the host's `Profile`. They evaluate the operation `file_change` at risk `R2Modify` against the orchestrator's host policy. Only `Allow` writes. `Ask` is refused (`file_change_approval_required`), `Deny` is refused (`file_change_policy_denied`).
- Revert needs the same decision for its write. Returning an already reverted change or settling one without a write needs none, and the state does not move on refusal.
- With a configured impact budget, a new change is admitted before the intent as action `file_change:<change_id>` with the changed file as its only declared value, through the same path as the runner tool (ADR 0178). Over budget, the task parks `waiting` / `budget` and the call returns `file_change_impact_wait`; no intent is stored and no file is touched.

- Intent validation runs before admission, and the intent transaction repeats it. If state changes between the two transactions and the insert is refused, the separate admission may still count.

## Consequences

- An `Assistant` profile cannot change files until an approval flow exists for this operation.
- An admitted file counts even if the write then fails. Revert is not admitted and does not lower the count.
- Budgeted file paths must meet the impact declaration grammar (at most 512 bytes, ASCII letters, digits and `_.:/@+-`). Other paths are refused with `impact_declaration_value` when the budget is configured.
- Changed files count per relative path; the same relative path under two roots counts once.
- The host declares the profile; the library cannot prove it.
- Still no runner, service, CLI or UI caller.

## Alternatives rejected

- A new approval flow for `Ask`: no caller exists to drive it.
- Skipping the policy check on revert: a denied project could still write through a revert.
