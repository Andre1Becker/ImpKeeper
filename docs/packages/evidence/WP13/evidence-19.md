# WP13 · Evidence 19

[Previous](evidence-18.md) · [Index](../WP13-live-ui-dashboards-slices.md)

## Slice proposal — Q1b reject stale task lists

- **Objective:** ignore obsolete task-list GET responses (started before a newer list load or before a confirmed submission that updated or refreshed the list) on success and failure, so they cannot replace the task list or selection, clear them, or overwrite the error or write status. A confirmed submission's created task stays present and selected when an older held list without it arrives; a later fresh reload still applies normally.
- **Non-goals:** no public client or API contract change, no storage format change, no change to the 256-row window or session-isolation behavior, no unrelated refactor, no change to labels or existing confirmation behavior.
- **Allowed files:** `ui/packages/design-system/src/components/LiveWorkspace.tsx`, `ui/apps/web/tests/live-workspace.test.tsx` and `docs/packages/evidence/WP13/evidence-19.md`. Tools: local Node toolchain only.
- **Acceptance checks mapped to tests:**
  - Hold a same-session reload GET, confirm a submission, verify the new task is selected, then release the older list without it: the row and selection remain, the write status stays, the reload control is enabled, and a later fresh reload replaces the list and selection normally: `keeps a confirmed task selected when an earlier held list reload returns without it`.
  - A failed obsolete reload after a confirmed submission neither clears the list or selection nor overwrites the error or write status: `ignores an obsolete failed list reload after a confirmed submission`.
  - An older held list that answers after a newer list load (success and failure cases) is ignored: `ignores an older held list that answers after a newer load (success)` and `ignores an older held list that answers after a newer load (failure)`.
  - The existing 256-entry window, session-isolation and reload tests in the same file remain green.
- **Budget:** one implementer, one independent reviewer, one focused local pass plus affected gates and CI; local fixtures only, no paid services or live devices.

## Implementation notes

- TDD RED (before the component change), from `ui/`: `npm test -- apps/web/tests/live-workspace.test.tsx` exited 1 with `4 failed | 101 passed (105)`. The four failures were the new stale-list tests above; existing 256-row, session-isolation and reload tests passed.
- TDD GREEN (after the component change), from `ui/`: `npm test -- apps/web/tests/live-workspace.test.tsx` exited 0 with `105 passed (105)`.
- Other local checks, from `ui/`: `npm run lint` exited 0; `npm run typecheck` exited 0; `npx prettier --check packages/design-system/src/components/LiveWorkspace.tsx apps/web/tests/live-workspace.test.tsx` exited 0.
- Implementation: a list-load sequence ref rejects responses from a load superseded by a newer load; a list-revision ref is incremented on a confirmed submission response so in-flight list reads started earlier become obsolete. Stale responses return before touching list, selection, error or write status, and only the latest list load clears the busy state.
- Files changed: `ui/packages/design-system/src/components/LiveWorkspace.tsx`, `ui/apps/web/tests/live-workspace.test.tsx`, `docs/packages/evidence/WP13/evidence-19.md` (new).

## Result — accepted with fixture evidence

- Status: accepted 2026-12-30 under the standing owner approval for quality slice Q1b.
- Implementation commit `cd1b04e`; CI run [52838878768](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52838878768) passed all four jobs (commit-policy, checks, ui, desktop). Acceptance commit `2340270` (docs-only) CI run [52842189960](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52842189960) passed all four jobs.
- Review: independent reviewer verdict **approve**, no blocking or major findings. Non-blocking notes: confirmed control/steer responses also merge the task list but do not bump the list revision (same stale-list class outside Q1b's submission scope, carried as a follow-up candidate for Q3b); a superseded null-list refresh falls back to the reload status without selecting the created task; a pre-existing `taskListRef`-in-effect race remains unchanged.
- Checks: RED before the fix `npm test -- apps/web/tests/live-workspace.test.tsx` exit 1, 4 failed / 101 passed (105); GREEN after the fix exit 0, 105 passed; `npm run lint`, `npm run typecheck`, `npx prettier --check` on both changed UI files exited 0; `graphify update .` exited 0.
- Checks not run: no Playwright/E2E or live-service run; behavior is covered by the focused Vitest file only. No contract, storage-format or public API change; the 256-row window and session isolation are unchanged.
