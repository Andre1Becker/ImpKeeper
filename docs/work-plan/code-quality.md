# Code quality follow-up — review and execution queue

**Planned only.** No implementation, release gate, priority change or automatic dispatch. Follow the [beta index](beta-release-ready.md) and [slice selection rules](../work-plan.md#slice-selection-and-parallel-work). These Q labels are local review IDs, not decision numbers.

## When to start

Finish active slices through review and CI before switching. At the next handoff, check the merged base, outstanding branches and file ownership. Prefer **Q1a then Q1b before further changes to task submission and reload**. Coordinate Q2 with the B5 script owner. Start structural work only after the affected fixes have regression coverage and overlapping changes have landed. Unrelated beta work and outstanding live evidence are not technical blockers. Do not mix a move with a behavior change.

## Review evidence

Selective review of `7b412bb` plus local work, not a release audit. The comparison point `0ebf088` was 27 commits ahead; the LiveWorkspace component was unchanged. Do not attribute local checks to that newer revision.

- Local baseline: `cargo test --workspace --all-targets --locked --offline -j 4` passed 1,896 tests (none ignored); `cargo fmt --all -- --check` passed. In `ui`, `npm run lint`, `npm run typecheck` and `npm test` passed (578 tests in 34 files).
- Two additional Vitest probes failed in an isolated copy using the existing golden task list and submit response. Q1 describes both orderings; these probes are not part of the baseline suite. No live service or database loss was demonstrated.
- Size at review, in lines including embedded tests: CLI `orchestrator_fixture.rs` 20,549; security `remote.rs` 20,037 (test section starts at 5,781); storage `extensions.rs` 6,393; `live-workspace.test.tsx` 5,765; `LiveWorkspace.tsx` 4,291; orchestrator `runner.rs` 4,094; security `product_api.rs` 3,480. Size guides inspection, not a defect count or a reason to split every file.

## Execution rules

One unchecked row per session, in listed order by default. Dependencies below are technical; serialize shared files even where independent. Use a clean worktree on the current upstream base. Limit edits to the named area, adjacent private modules, focused tests and owning brief/evidence. Budget per row: one implementer, one independent reviewer, one focused local pass plus affected gates and CI; no paid services or live devices. Split at the stated boundary if more work is needed.

Reproduce defects before editing. If already fixed, record the covering test or add missing coverage, not a second fix. Use deterministic deferred responses, not sleeps. Preserve public APIs, storage formats, authorization, [Signature layout](../round-34-decisions.md) and unknown-write handling. Record the commit, actual checks, review and CI in the owning brief before marking a row complete. No package or phase closes here.

## Correctness first

[WP12 interface](../packages/WP12-interface.md) and [WP13 live UI](../packages/WP13-live-ui-dashboards.md): use `ui/packages/design-system/src/components/LiveWorkspace.tsx`, its `live.ts` client in `src/` and `ui/apps/web/tests/live-workspace.test.tsx`. Run `npm test -- apps/web/tests/live-workspace.test.tsx` from `ui`, plus lint and typecheck.

- [x] **Q1a — High, reproduced: preserve newer drafts.** DONE `ff4bbdb`; review approve (0 blocking); local live-workspace 101 passed, lint/typecheck/prettier; CI run 52835748769 green; evidence [WP13 evidence-18](../packages/evidence/WP13/evidence-18.md). No prerequisite. Hold the confirmed POST for `task-gamma`; type `NEW DRAFT` and verify project storage before releasing the 201. The input became empty; the success path also writes an empty draft (lines 1098–1101, 1246–1252). Clear only the submitted revision. Assert the new goal and changed task ID survive, the goal survives reopening, the original payload went once, and unchanged fields still clear on success. A failure must retain the draft.
- [x] **Q1b — Medium, reproduced: reject stale lists.** DONE `cd1b04e`; review approve (0 blocking); local live-workspace 105 passed, lint/typecheck/prettier; CI run 52838878768 green; evidence [WP13 evidence-19](../packages/evidence/WP13/evidence-19.md). Independent of Q1a but same files. Hold a same-session reload GET, confirm a submission, verify the new task is selected, then release the older list without it. The row disappeared (779–806, 1120–1129). Protect list and selection from obsolete success and failure responses. A later fresh reload must still apply; preserve the 256-row window and session isolation.

[WP02 security](../packages/WP02-security-vault.md): both Q2 rows require the B5 owner to hand off or publish `scripts/mvp/b5-phone-revocation.py`. It was untracked at review, not part of `0ebf088`. Recheck the delivered version first; do not recreate or overwrite another session's script. Use offline Python tests with temporary files and a disposable loopback fixture only.

- [ ] **Q2a — Medium, static mismatch: normalize the browser origin.** The script includes `:443` (45, 70); URL serialization omits it. `serve.rs` passes allowed origins through and `remote.rs:1242–1247` compares strings ignoring case. Browser refusal was not tested live. Match the browser for 443 and 8443 while preserving the bind port. Verify unrelated origins remain refused; do not relax CSRF or origin checks.
- [ ] **Q2b — Cleanup risk, not reproduced.** An exception during shutdown can skip token and key removal (101–116). Attempt each cleanup independently. Inject service and fixture shutdown errors; verify both files are removed when possible, one unlink failure does not skip the other, failures are reported without secrets or false success, and evidence remains.

## Incremental restructuring

- [x] **Q3a — WP12/13, response contract risk.** DONE `0e2536a`; review approve (0 blocking); local live-workspace 110 passed, lint/typecheck/prettier; CI run 52842909625 green; evidence [WP13 evidence-20](../packages/evidence/WP13/evidence-20.md). No defect observed. `sessionFetch` casts a partial object to `Response` (496–502). Use a real response or an explicit narrow contract. Check body consumption, current versus stale 401, transport failure and 5xx write uncertainty without resending a write. Use the Q1 checks.
- [x] **Q3b — WP12/13, isolate task state.** DONE `6f8b970`; review approve (0 blocking); local live-workspace 110 passed, lint/typecheck/build, 3 focused Playwright checks; CI run 52847181415 green; evidence [WP13 evidence-21](../packages/evidence/WP13/evidence-21.md). Requires Q1a and Q1b. Extract submission, draft and list reconciliation behind a private task-state boundary; leave session lifetime and presentation outside. Run both regression tests, reconnect and keyboard submission. Keep labels, focus and selection unchanged. Defer unrelated panels.
- [ ] **Q4 — WP02, separate remote tests.** After overlapping remote changes land, move one coherent group of origin/session tests to a private test module under `crates/impkeeper-security/src/remote/`. Compare test inventory and run `cargo test --locked -p impkeeper-security remote`. Preserve refusal and audit assertions. No production authorization rewrite.
- [ ] **Q5a — [WP05](../packages/WP05-orchestrator.md), runner.** Isolate claim cancellation from `runner.rs` in a private module. Run affected `impkeeper-orchestrator` tests for released claims, emergency stop and lease replacement. Preserve safe points, journal outcomes and the documented failed-read policy.
- [ ] **Q5b — [WP09](../packages/WP09-extension-manager.md), storage.** Independent of Q5a. Extract one extension read/projection family from `impkeeper-storage/src/extensions.rs`. Verify identical results, ordering, project isolation and refusal cases with focused storage tests. No migration or transaction changes.
- [ ] **Q6 — [WP01](../packages/WP01-foundation.md), maintainability report.** After the first extraction, add an opt-in local report under `scripts/` with a fixture test. Compare changed file sizes against a supplied base, distinguish tests and fixtures, show unknown classification explicitly and check a growing fixture plus a pure move. No mandatory CI threshold, monitoring or blanket refactor. Use the report to decide whether the CLI fixture merits its own slice.
