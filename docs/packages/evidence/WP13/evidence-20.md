# WP13 · Evidence 20

[Previous](evidence-19.md) · [Index](../WP13-live-ui-dashboards-slices.md)

## Slice proposal — Q3a response contract safety

- **Objective:** remove the unsafe partial-object cast in `sessionFetch` while keeping the response contract consumed by the live client unchanged: writes and 401 responses still expose the exact status, headers and once-consumed text body, current-session 401 responses still end the session, stale 401 responses from an earlier session epoch do not, transport failures reject and mark the write outcome unknown, 5xx writes mark the outcome unknown, and the UI never resends a write.
- **Non-goals:** no public client or API contract change, no storage format change, no new dependency, no unrelated refactor, no change to labels, session-epoch handling, write-outcome tracking or stream response behavior.
- **Allowed files:** `ui/packages/design-system/src/components/LiveWorkspace.tsx`, `ui/apps/web/tests/live-workspace.test.tsx` and `docs/packages/evidence/WP13/evidence-20.md`. Tools: local Node toolchain only.
- **Acceptance checks mapped to tests:**
  - `sessionFetch` returns a real `Response` and no longer casts a partial object: `returns a real Response from sessionFetch without a partial-object cast`.
  - A write response body is consumed exactly once as text while the created task outcome still succeeds: `consumes a write response body once as text and keeps the write response`.
  - A current-session 401 response body is consumed exactly once and ends the session; an earlier connection's 401 is still ignored: `consumes a 401 response body once and ends the current session` and the existing `ignores a refusal that belongs to an earlier connection`.
  - A write that breaks off in transport or gets a 5xx response marks its outcome unknown without resending the write: `marks a write that breaks off in transport as uncertain without resending it` and `marks a write that returns a 5xx refusal as uncertain without resending it`; the existing unknown-outcome and refused-write tests remain green.
  - The existing Q1a/Q1b, 256-entry window, session-isolation and reload tests in the same file remain green.
- **Budget:** one implementer, one independent reviewer, one focused local pass plus affected gates and CI; local fixtures only, no paid services or live devices.

## Implementation notes

- TDD RED (before the component change), from `ui/`: `npm test -- apps/web/tests/live-workspace.test.tsx` exited 1 with `1 failed | 109 passed (110)`. The only failure was the new contract guard (`returns a real Response from sessionFetch without a partial-object cast`); the four new characterization tests passed against the existing behavior.
- TDD GREEN (after replacing the cast with a real `Response`), from `ui/`: `npm test -- apps/web/tests/live-workspace.test.tsx` exited 0 with `110 passed (110)`.
- Other local checks, from `ui/`: `npm run lint` exited 0; `npm run typecheck` exited 0; `npx prettier --check packages/design-system/src/components/LiveWorkspace.tsx apps/web/tests/live-workspace.test.tsx` exited 0; `graphify update .` from the worktree root exited 0.
- Implementation: `sessionFetch` rebuilds a real `Response` from the once-read response text, the original status and the original headers; null-body statuses (`204`, `205`, `304`) pass a null body. The write/401 response contract, body-consumption ordering, session-epoch guard and write-outcome tracking are unchanged.
- Files changed: `ui/packages/design-system/src/components/LiveWorkspace.tsx`, `ui/apps/web/tests/live-workspace.test.tsx`, `docs/packages/evidence/WP13/evidence-20.md` (new).
