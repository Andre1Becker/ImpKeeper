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

## Result — accepted with fixture evidence

- Status: accepted 2026-12-30 under the standing owner approval for quality slice Q3a.
- Implementation commit `0e2536a`; CI run [52842909625](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52842909625) passed all four jobs (commit-policy, checks, ui, desktop). Acceptance commit `7c78817` (docs-only) CI run [52846177428](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52846177428) passed all four jobs.
- Review: independent reviewer verdict **approve**, no blocking or major findings. Non-blocking notes: the rebuilt `Response` drops the original `statusText` (no consumer reads it) and re-encodes text as UTF-8 (round-trips for UTF-8); the no-cast guard is a source-text regex backed by behavioral tests, and the write test sets an unasserted `x-trace` header so header preservation rests on code inspection; no characterization test drives a null-body status (204/205/304) through the write/401 rebuild path, which the code handles explicitly.
- Checks: RED before the fix `npm test -- apps/web/tests/live-workspace.test.tsx` exit 1, 1 failed / 109 passed (110); GREEN after the fix exit 0, 110 passed; `npm run lint`, `npm run typecheck`, `npx prettier --check` on both changed UI files exited 0; `graphify update .` exited 0.
- Checks not run: no Playwright/E2E or live-service run; behavior is covered by the focused Vitest file only. No contract, storage-format or public API change; Q1a/Q1b regression tests stay green.
