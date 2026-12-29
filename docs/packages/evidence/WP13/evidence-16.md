# WP13 · Evidence 16

[Previous](evidence-15.md) · [Index](../WP13-live-ui-dashboards-slices.md) · [Next](evidence-17.md)

## Accepted slice — Versioned product API contract and durable task/event stream binding

- Status: owner-accepted 2026-12-20 under the standing owner approval; local fixture/gate evidence and passing remote CI run [50631331091](https://github.com/Andre1Becker/SynapBench/actions/runs/50631331091) on `f05b92d` recorded below. Documentation-only proposal CI run [50628549879](https://github.com/Andre1Becker/SynapBench/actions/runs/50628549879) passed on `608cba8`.
- Contract boundary: `docs/contracts/product-api-contracts.md` version 1 (`PRODUCT_API_CONTRACT_VERSION = 1`) over the existing `/api/v1` routes and WP02 session/CSRF/Origin/allowed-project boundary; ADR 0081 recorded when the slice starts; SQLite schema 31 unchanged, no migration (the existing `events`, `retention_floor`, `tasks` tables and `Database::replay`/`list_tasks`/`get_task` read APIs suffice); new server entry point accepts a durable product data source next to the existing in-memory fixture source.
- Reviewer: owner for scope and budget; independent read-only review over the full diff before commit.

Objective: deliver the versioned product API contract and the durable read-only task/event stream binding on the WP02 remote boundary, proven with local SQLite fixtures and loopback TLS.

Non-goals (this slice): no UI or TypeScript changes; no write routes (control, approval, steering, emergency stop), no context/management views; no schema migration or new event types; no new mandatory runtime dependencies; no live accounts, credentials, paid calls, external telemetry, remote deployment or schedules; no WP10 analytics aggregation.

Allowed files and tools: `docs/contracts/product-api-contracts.md`, this brief, `docs/packages/README.md`, `docs/roadmap.md`, `docs/work-plan/interface.md`, `docs/adr/0081-*.md` and `docs/adr/README.md`, `crates/synapbench-security` (remote boundary and new product API module/tests), existing `crates/synapbench-storage` read APIs without schema changes (only if a test-exposed read helper is needed), `Cargo.toml`/`Cargo.lock` only if a dependency is added (expected none), local Git/secret-scan tooling. No live services or network egress.

Ordered scope items:

1. Record `docs/contracts/product-api-contracts.md` version 1: routes `GET /api/v1/projects/{project}/tasks` (deterministic bounded listing, cap 256 with `truncated` flag), `GET /api/v1/projects/{project}/tasks/{task}` (task detail), and `GET /api/v1/projects/{project}/tasks/{task}/events` (SSE, optional signed `cursor` query); exact JSON key sets for task summary and event envelope; SSE frame format with per-event signed cursor; fixed error labels and HTTP statuses (`invalid_cursor`, `cursor_binding_mismatch`, `resync_required`, `not_found`, `project_not_allowed`); inherited WP02 authorization, session-revocation stream close, fail-closed redaction and no-hidden-reasoning rules; unknown/forged query parameters rejected. ADR 0081 records the boundary between the WP02 remote server, the durable product data source and the retained in-memory fixture source.
2. Implement the durable product data source (`ProductDataSource` trait and SQLite-backed adapter in `synapbench-security`) mapping `Database::list_tasks`, `Database::get_task` and `Database::replay` outcomes into fixed product DTOs and error labels; map task-not-found/project-mismatch to `not_found`, cursor errors and future cursors to `invalid_cursor`, cursor binding mismatches to `cursor_binding_mismatch`, and retention gaps to `resync_required` with `min_seq`.
3. Bind task list/detail GET routes on the WP02 remote boundary (server-derived project scope, bounded listing, audit of denied requests). Keep the existing in-memory fixture source and routes unchanged for the current remote tests.
4. Implement the durable SSE stream: pre-stream replay from the saved cursor (or earliest retained event when absent), one frame per stored event in ascending sequence with a per-event signed cursor, live follow of newly stored events without duplicates or gaps, in-stream `resync` frame and stream close when the retention floor advances past the last sent sequence, and stream close on session revocation/expiry or shutdown. Outgoing payloads pass the redactor fail-closed.
5. Prove with real loopback TLS + SQLite fixture tests (new unit tests in `crates/synapbench-security`): exact key sets and bounded-listing truncation; replay resume after reconnect with no duplicates/gaps; live follow with a second connection appending events; second client ordered stream; tampered/malformed/unsupported/future/cross-project/cross-task cursor failures; pre-stream and in-stream resync; anonymous, revoked-session, foreign-project and cross-task denial; session revocation closes an active stream; stored-canary redaction and absent hidden-reasoning keys. Run the repository gates, docs-link test and secret scan.

Observable acceptance tests:

- Task list returns the documented key set, deterministic order, `truncated` false up to 256 tasks and true beyond the cap.
- Task detail returns the documented key set for an existing task and `not_found` for a missing task or a task in another project.
- Stream without a cursor replays retained events in ascending sequence; with a saved cursor it replays only later events; reconnecting with the last received cursor produces no duplicate and no gap; events appended while connected arrive once in order.
- Tampered, malformed, unsupported-version and future cursors return `invalid_cursor`; cross-project and cross-task cursors return `cursor_binding_mismatch`; a cursor behind the retention floor returns `resync_required` (pre-stream 409, in-stream `resync` frame then close).
- Anonymous and revoked sessions and a foreign project are denied; revoking the session during an open stream closes the stream.
- A registered canary never appears in a frame or fixture output; streamed frames contain only stored envelope keys and payload keys (no added reasoning fields); a failing/redacting boundary fails closed.
- Contract, ADR, brief, index, roadmap and work-plan docs links pass; all gates and secret scan pass; evidence is labelled local fixture/loopback evidence only.

Proposed budget: cap 8 agent-hours, €0 external spend, local SQLite fixtures, loopback TLS and pinned package downloads only. Stop if external access, credentials, spending, remote deployment or a new mandatory runtime dependency would be needed.

Carried forward: WP12 shell live binding and reconnect UX, approval/steering/control routes, context monitor/provider limits/subagent status, management views and dashboards, WP10 analytics, live second-device MVP demonstration, WP12 closure and Gate D.

## Result

### Owner decision — first slice approved, 2026-12-20

Under the standing owner approval recorded in [AGENTS.md](../../../../AGENTS.md) on 2026-12-18, the owner approved this brief and its first slice (versioned product API contract and durable task/event stream binding) on 2026-12-20: scope item 1 deliverables, allowed files and tools, acceptance tests and the cap of 8 agent-hours with €0 external spend. Implementation is authorized and in progress; later slices remain separately budgeted and not authorized. This approval accepts no result.

### First-slice result — 2026-12-20 (local fixture and gate evidence and remote CI run 50631331091; accepted under the standing owner approval)

- **Changes:** recorded the product API contract version 1 (`PRODUCT_API_CONTRACT_VERSION = 1`) in [`docs/contracts/product-api-contracts.md`](../../../contracts/product-api-contracts.md) and [ADR 0081](../../../adr/0081-wp13-product-api-durable-stream.md); added `synapbench_security::product_api` with the `ProductDataSource` trait, the SQLite-backed `StorageProductData` adapter over the existing task list/detail and signed replay read paths, and the fixed task/event/frame key sets and error labels; added `start_server_with_product_data` (the existing `start_server` in-memory fixture source and routes are unchanged); added read-only `GET /api/v1/projects/{project}/tasks`, `GET /api/v1/projects/{project}/tasks/{task}` and the stored-event SSE stream with signed per-event cursors, pre-stream and in-stream resync, session-revocation/expiry close and fail-closed outgoing redaction; added `Database::list_tasks_bounded` (SQL `ORDER BY task_id LIMIT` page, no schema change) and made `Database::replay` read task, retention floor, maximum sequence and events from one deferred read snapshot with floor-minus-one treated as the last known position; added nine product API fixture tests in `crates/synapbench-security/src/remote.rs` (`product_api_tests`) and updated `docs/contracts/security-contracts.md`, `docs/adr/README.md`, the package index, roadmap and work-plan interface page. No migration, event-type change, new dependency, TypeScript or UI change.
- **Commands actually run (local fixture and gate evidence):** `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`; `cargo test --workspace --all-targets --locked --no-fail-fast` (798 passed, 0 failed across 80 test targets; includes the docs-link test, the security library's 70 tests with all nine new `product_api_tests`, and the storage replay/cursor suites); `cargo deny check` (advisories, bans, licenses and sources ok); gitleaks over the tracked plus new non-ignored snapshot with `.gitleaks.toml` → no leaks found.
- **Independent review:** one fresh read-only review over the full diff found no blocking defect and four important plus six minor findings; all were fixed or documented before the final gate run with regression tests: `Database::replay` now reads from one deferred SQLite snapshot (concurrent prune can no longer move the floor between statements and skip events); a fully pruned task resumes cleanly at a `min_seq - 1` cursor instead of returning `invalid_cursor` (floor-minus-one is the last known position, future-cursor check after the resync check); added scripted-source tests for non-monotonic and duplicate delivery fail-closed, a frame-helper test for redaction/key-name fail-closed, a `source_unavailable` 503 test without a cursor secret, a revoked-session 401 check, a foreign-project stream JSON denial body, an expiry-close check with audit reason, and join timeouts in the stream tests; the stream's foreign-project denial now carries the documented JSON body, the in-stream resync frame passes the same redaction/exact-key checks, `handle_stream` requires exactly seven path segments, task listing uses the bounded SQL page, and audit reasons/write-failure closures are labelled consistently. Known limitation documented and carried forward: an abandoned idle product stream is noticed on the next write failure and ends on session expiry (3600 s), revocation or shutdown; explicit disconnect probing, per-stream accounting and stream caps remain open.
- **Evidence boundary:** local fixture/loopback TLS evidence only (generated rcgen certificates, temporary SQLite databases, injected fixed clock, synthetic canary); no live provider, account, credential, paid call, deployed product server or network egress was used. No UI binding, write/control/approval/steering routes, management views, analytics or generated TypeScript types exist in this slice; WP13 closure and Gate D remain open.
- **Budget/usage:** approximately 20 minutes wall-clock since the approval commit for implementation, review fixes and gates; €0 external spend, local toolchain and pinned packages only; token usage is not exposed by this runtime and was not estimated.
- **Risks/carry-forward:** idle-stream polling load and missing stream caps; WP12 shell live binding and reconnect UX, approval/steering/control routes, context monitor/provider limits/subagent status, management views and WP10 analytics; shared TypeScript API/event types (Round 14 Q219); live second-device MVP demonstration, packaged installers, WP13 closure and Gate D remain carried forward and evidence-gated.
- **Owner acceptance (2026-12-20):** accepted as the WP13 first slice under the standing owner approval recorded in [AGENTS.md](../../../../AGENTS.md) on 2026-12-18; local fixture/gate evidence recorded above; remote CI run [50631331091](https://github.com/Andre1Becker/SynapBench/actions/runs/50631331091) on `f05b92d` passed all jobs (checks, ui, desktop, commit-policy); later slices remain proposed and unauthorized. WP13 closure and Gate D remain open.

## Accepted slice — anchored scrolling in the live task stream

**Status: accepted 2026-12-26 under the standing owner approval**, with independent re-review and passing [CI 51943812640](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51943812640) (`1e6b1eac378e98f7192f2a56c6933b6ec583924f`; checks, UI, commit policy and desktop passed). Part of [MVP task list](../../../mvp-task-list.md) item 6; WP13 and the MVP demonstration gate remain open.

- **Objective:** the bounded `Recorded events` list of the connected live view follows the latest event, keeps the reader's position while they are scrolled up, and offers an explicit `Jump to latest` button that restores following. The state is view-local and starts fresh for each project, task and restarted stream. Incoming events never move focus.
- **Non-goals:** no API, Rust, request, stored data or contract shape change; no free text, grouping, group identifiers, diff or activity schema; no change to replay or refusal handling or the fixture `Shell`; no second-device, provider, cancellation or packaging work.
- **Allowed files:** `ui/packages/design-system/src/components/` and `src/styles/`, `ui/apps/web/tests/`, `ui/apps/web/e2e/`, `ui/flake-policy.json` (new critical e2e title) and this file. Tools: local Node toolchain and Chromium.
- **Acceptance:** jsdom and real Chromium with events appended to an open stream: follows at the bottom; holds position when scrolled up; `Jump to latest` works by keyboard and restores following; a task switch starts at the latest; the list keeps its accessible name and keyboard focusability; 390 px without horizontal overflow and axe clean; UI format, lint, typecheck, unit, policy, build and e2e gates and docs links pass.
- **Budget:** maximum 45 minutes wall-clock, EUR 0, local only, mocked product API.

**Local result (2026-12-26):**

- `LiveEventList.tsx` holds the view-local follow state; no contract version change, as no request, payload, route or stored data changes.
- jsdom (simulated layout): 4 of the 5 new tests failed before the component existed; the focus test is a regression guard and already passed.
- From `ui/`, exit 0: `npm run format:check`, `lint`, `typecheck`, `test` (472 passed), `policy:check` (104 critical, 0 quarantined), `test:e2e` (builds, then 104 passed). The new Chromium test appends to an in-page open stream with the other routes mocked.
- Not run locally: desktop smoke or full Rust workspace gates; both ran in remote CI. Browser evidence is against a mocked API, not a real `serve` process, physical phone, screen reader or touch device.

**Independent review and resize regression fix (2026-12-26):**

- Review finding: narrowing the list from about 700 to 300 px rewrapped rows, native scroll anchoring moved the list, and following switched off for good.
- Fix: native anchoring is off while following and stays on for a reader away from the end; a `ResizeObserver` re-pins a following list; only a move up from the last followed position ends following, so a late scroll event after a layout change does not.
- The existing Chromium test now uses mixed row heights and resizes between 700 and 300 px viewport widths, following and reading away from the end, with appends. It failed on the previous component (107 px from the end after a resize) and passes with the fix. Test title unchanged.
- Known limit: if widening shrinks the content until a reader near the end is at the end, following resumes.
- From `ui/`, exit 0: `npm run format:check`, `lint`, `typecheck`, `test` (472 passed), `policy:check` (104 critical, 0 quarantined), `test:e2e` (builds, then 104 passed).
- Independent re-review accepted the fix. In remote CI the desktop smoke exercises the fixture shell, not the live event list. The docs-link check passed locally (1 test); commit policy passed on both implementation commits. No paid services or provider calls; implementation and review fit the 45-minute budget. Token usage was not recorded.

## Accepted slice — grouped effect activity in the live task stream

**Status: accepted 2026-12-26 under the standing owner approval**, with independent review and passing [CI 51949847391](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51949847391) (`6948bcb5b7c3481a72d5877f9e4d803c3a8c8142`; checks, UI, commit policy and desktop passed). Part of [MVP task list](../../../mvp-task-list.md) item 6; WP13 and the MVP demonstration gate remain open. Decision: [ADR 0167](../../../adr/0167-wp13-live-grouped-effect-activity.md).

- **Objective:** the `Recorded events` list of the connected live view shows the `effect_*` events of one effect (same task, `idem_key` and `effect_id`) as one entry with the latest state, expandable to the events in `seq` order. Interleaved effects, replay and reconnect do not duplicate entries. A missing or malformed id leaves the event an ordinary row. Payload content is never rendered.
- **Non-goals:** no diffs or tool result content, no API, Rust, schema or contract version change, no fixture `Shell` redesign, no second-device, cancellation or packaging work.
- **Allowed files:** `ui/packages/design-system/src/`, `ui/apps/web/tests/`, `ui/apps/web/e2e/`, `ui/flake-policy.json`, `ui/README.md` and documentation. Tools: local Node toolchain and Chromium.
- **Acceptance:** jsdom and real Chromium: grouping, latest state and expansion; opening and closing does not move the reader; follow and `Jump to latest` stay intact; keyboard operable with an accessible name; incoming events move no focus; 390 px without horizontal overflow and axe clean; UI format, lint, typecheck, unit, policy and e2e gates and docs links pass.
- **Budget:** maximum 90 minutes wall-clock, EUR 0, local only, mocked product API.

**Local result (2026-12-26):** independent review approved; its findings are fixed below.

- `liveEntries` in `activity.ts` groups; `LiveEventList.tsx` holds the view-local expanded state. The six emitted effect event types carry both `idem_key` and `effect_id`; `effect_compensated` has no producer and is grouped if it has them. No contract version change.
- jsdom: the 4 new tests failed before the implementation (472 others passed).
- From `ui/`, exit 0: `npm run format:check`, `lint`, `typecheck`, `test` (477 passed), `policy:check` (106 critical, 0 quarantined), `test:e2e` (builds, then 106 passed).
- Review fixes added a cursor-reconnect unit test (one open entry, two events), a Chromium case for a row added to an open entry above a non-following reader, and a short-list collapse that restores following.
- Chromium keeps the reader in place there through native scroll anchoring; browsers without it may shift the rows. No `scrollTop` compensation was added. Collapsing near the end can also shift the toggle, because the browser clamps `scrollTop`.
- With the follow update on toggle removed, the short-list Chromium test failed; with it restored, the full run passed.
- Not run locally: desktop smoke and Rust workspace gates apart from the docs-link test. Browser evidence is against a mocked API, not a real `serve` process, physical phone, screen reader or touch device.
