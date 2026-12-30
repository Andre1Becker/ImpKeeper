# WP13 · Evidence 18

[Previous](evidence-17.md) · [Index](../WP13-live-ui-dashboards-slices.md)

## Slice proposal — Q1a preserve newer task drafts

- **Objective:** after a confirmed task submission succeeds, clear the task id input, goal input and stored project goal draft only when the current value still equals the submitted revision. A newer edit typed while the POST is in flight survives in the form and in project storage, the original payload is sent once, and a failed submission keeps the draft.
- **Non-goals:** no public client or API contract change, no storage format change, no stale task-list fix (Q1b), no unrelated refactor, no change to labels or existing confirmation behavior.
- **Allowed files:** `ui/packages/design-system/src/components/LiveWorkspace.tsx`, `ui/apps/web/tests/live-workspace.test.tsx` and `docs/packages/evidence/WP13/evidence-18.md`. Tools: local Node toolchain only.
- **Acceptance checks mapped to tests:**
  - Newer goal and changed task id typed during a held 201 survive, storage shows `NEW DRAFT` before release, the goal survives remount, and the original POST payload went once: `keeps a newer task id and goal draft typed during a held submission and across reopening`.
  - Unchanged task id still clears while a newer goal draft survives: `clears an unchanged task id while preserving a newer goal draft on success`.
  - Unchanged goal draft still clears while a newer task id survives: `clears an unchanged goal draft while preserving a newer task id on success`.
  - A failed confirmed submission retains the draft: `retains the draft when a confirmed submission fails`.
  - Existing unchanged-field clearing and storage-refusal behavior remains covered by the full live-workspace test file.
- **Budget:** one implementer, one independent reviewer, one focused local pass plus affected gates and CI; local fixtures only, no paid services or live devices.

## Implementation notes

- TDD RED (before the component change), from `ui/`: `npm test -- apps/web/tests/live-workspace.test.tsx` exited 1 with `3 failed | 98 passed (101)`. The failures were the three success-path preservation tests above; the failure-retention test passed against the unchanged code as a guard.
- TDD GREEN (after the component change), from `ui/`: `npm test -- apps/web/tests/live-workspace.test.tsx` exited 0 with `101 passed (101)`.
- Other local checks, from `ui/`: `npm run lint` exited 0; `npm run typecheck` exited 0; `npx prettier --check packages/design-system/src/components/LiveWorkspace.tsx apps/web/tests/live-workspace.test.tsx` exited 0.
- Implementation: current task id and goal inputs are mirrored in refs; the success path clears each input and the stored goal draft only when its current value equals the submitted revision. The failure path is unchanged.
- Files changed: `ui/packages/design-system/src/components/LiveWorkspace.tsx`, `ui/apps/web/tests/live-workspace.test.tsx`, `docs/packages/evidence/WP13/evidence-18.md` (new).
