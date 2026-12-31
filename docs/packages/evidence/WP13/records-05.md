# WP13 · Records 05

[Previous](records-04.md) · [Index](../../WP13-live-ui-dashboards.md)

## Slice proposal — U1 close replay gaps on disconnect, cursor expiry and revocation (beta U1)

Recorded under the standing owner approval for beta U1, before implementation. Scope: the [beta U1 row](../../../work-plan/beta-workbench.md) ("Close replay gaps on disconnect, cursor expiry and revocation. Keep pending approvals and steering consistent without repeating a command."). Lead brief [WP13](../../WP13-live-ui-dashboards.md), interface brief [WP12](../../WP12-interface.md), predecessors H3 (accepted with fixture evidence) and B4 (accepted fixture-backed; live second-device evidence open).

### Gap analysis (at `e4bc936`)

| Item | State | Evidence |
|---|---|---|
| 1. Stream replay on disconnect | present; real-process proof partial | Signed-cursor stream: `?cursor=` parsing `crates/impkeeper-security/src/remote.rs:2479`, handler `:2561`, pre-header replay `:2587`, follow-up poll replay `:2695`, frame `id: <seq>` `:2537`. Client reconnects with the last received cursor and fails closed on duplicate or out-of-order frames `ui/packages/design-system/src/live.ts:3738`, `:1022`; restored stored cursor `:3751`. Evidence: `product_api_stream_replays_reconnects_follows_live_and_redacts` `remote.rs:7936`, real-process read-only `crates/impkeeper-cli/tests/service_product_api.rs:933`, UI `ui/apps/web/tests/live-workspace.test.tsx:467`, `ui/packages/design-system/tests/live.test.ts:3297`. Gap: no real-process test where a task command runs while the browser is disconnected and the reconnected replay is compared with a full snapshot. |
| 2. Cursor expiry | present; UI reload proof partial | Pre-stream `409 resync_required` with `min_seq` `remote.rs:2597`, `:2375`; in-stream `event: resync` frame and close `:2719`, `:2543`; client maps the 409 to a visible resync outcome `live.ts:3794`, clears the stored cursor `ui/packages/design-system/src/components/LiveWorkspace.tsx:1063`, shows the resync banner `:2607`; `Restart stream` `:1090` reopens without a cursor (full replay from sequence 0). Evidence: `remote.rs:8279`, `:8466`, `live-workspace.test.tsx:4761`. Gap: no test asserting that after a resync the UI reloads the full snapshot from the start without duplicates or a resent command. |
| 3. Revocation | **proven production gap** | `authenticate` refuses an inactive session with `401 {"error":"session expired or revoked"}` `remote.rs:1218`; the stream loop checks `session_active` at `:2666` **after** it has drained the pending batch at `:2625` and then calls `replay_events` again at `:2695` before the next check. A replay batch (or a resync frame) returned after revocation or expiry is therefore written to the revoked session's stream at `:2637`-`:2663` / `:2722`. Tests prove close-on-revocation and route refusals (`remote.rs:8063`, LAN TLS `service_product_api.rs:4529`, `:4560`, `:4563`) but none asserts that no event is emitted after revocation. |
| 4. Pending approvals and steering consistent without repeating a command | partial (evidence gap) | Approval decisions refuse a second decision with `invalid_transition` `remote.rs:16131`; steering refuses a stale `expected_version` with `version_conflict` `remote.rs:14559`; the UI stream reducer fails closed on a duplicate frame `live.ts:1022` and every write keeps the connection-epoch guard (`confirmApproval` `LiveWorkspace.tsx:1519`, guard `:1547`; `confirmSteer` `:1373`) and is sent once per confirmation. Gap: no test carries steering state across a disconnect and proves the reconnected list equals the full snapshot and that repeating the same command is refused with no second `task_steered` event. |
| 5. Scope | bounded | No new shape, route or contract version is needed; item 2's "reload a full snapshot" is the accepted `Restart stream` path (interface contract, live cursor retention), not a new automatic behaviour. |

### Objective

Close the proven revocation delivery gap in the product event stream and add the missing replay/resync/revocation/approval-and-steering consistency evidence: the stream stops emitting events (and resync frames) as soon as the session is no longer active; a real-process loopback test proves reconnect replay around a steering command matches a full snapshot, that repeating the same steering request is refused without a second `task_steered` event, and that a revoked session's cursor replay is refused with `401`; focused UI fixture tests prove a steering event replayed across a reconnect is shown once with no command sent and that a resync followed by `Restart stream` reloads the full snapshot from the start.

### Non-goals

Live LAN/TLS second-device owner runs (U9), live provider calls, credentials or paid services; new management views (U3/U4/U5); packaged installers; WP13 closure and Gate D; any change to the conversation stream (`handle_product_chat_stream`); any new contract shape or version bump.

### Contracts

[Product API contracts](../../../contracts/product-api-contracts.md) stream section and [interface live contracts](../../../contracts/interface-live-contracts.md) (SSE decoding and stream state, live cursor retention) unchanged in shape; `PRODUCT_API_CONTRACT_VERSION` stays 28 and `UI_CONTRACT_VERSION` stays unchanged. One wording clarification records that the stream handler re-checks session validity before writing a batch and before each replay poll. No ADR is expected: the fix corrects the order of existing checks inside the accepted contract; if the implementation needs a real trade-off, the next free ADR number (verified with `ls docs/adr | sort | tail -3` at commit time; next free is 0212) is used.

### Allowed files

`crates/impkeeper-security/src/remote.rs` (stream handler and its tests), `crates/impkeeper-cli/tests/service_product_api.rs` (real-process loopback tests), `ui/apps/web/tests/live-workspace.test.tsx` (focused UI fixture tests), `docs/contracts/product-api-contracts.md` (wording clarification only), `docs/packages/evidence/WP13/records-05.md`, `docs/packages/WP13-live-ui-dashboards.md`, `docs/packages/WP12-interface.md` (cross-link), `docs/work-plan/beta-workbench.md` (U1 row), `docs/work-plan/beta-release-ready.md` (phase 4 cell and next implementation line only, index under 2 KiB).

### Acceptance checks

- `file:line` gap table above and an honest result status per item.
- Non-vacuous Rust test: a scripted product source whose second `replay_events` call blocks while the session is revoked delivers only the first frame; the stream closes with one `session_inactive` audit row and no further frame.
- Real-process loopback `impkeeper serve --api-write` test: stream, disconnect, steer, reconnect with the last cursor, replayed sequences equal the full snapshot's tail, the full snapshot matches; repeating the identical steer request answers `409 {"error":"version_conflict"}` with still one `task_steered` event and `steering_version` 1; after revocation the reconnected stream closes and a cursor replay answers `401` with no event frame.
- UI fixture tests: a steering event replayed after a reconnect is shown once and no `POST` is sent; a resync followed by `Restart stream` opens a stream without a cursor, shows the full snapshot once and sends no `POST`.
- Existing Rust and UI stream/replay/auth tests stay green for the touched targets; `cargo fmt --all --check`, focused Rust tests, strict clippy on the touched crates, `docs_links`, `./node_modules/.bin/vitest run <focused>` and `./node_modules/.bin/prettier --check <touched>` for the UI test change.

### Budget

One implementation session (cap 4 agent-hours); fixtures only, no live provider calls, no paid services.

## Result

Pending implementation.

## Open / carried forward

- Item 1: present before; real-process reconnect-replay proof added by this slice.
- Item 2: present before; UI full-snapshot reload proof added by this slice.
- Item 3: partial before (delivery window after revocation); fixed and proven by this slice.
- Item 4: partial before (API-level refusals proven, reconnect-carried steering state not); real-process and UI proofs added by this slice.
- Still open for U2-U11: redacted diff replay (U2), management control binding (U3/U4/U5), composer recommendation (U6), layout validation/implementation (U7/U8), live LAN/TLS second-device evidence (U9), doctor checks (U10), final review (U11), WP13 closure and Gate D. The accepted interface contract keeps `Restart stream` explicit after a resync; no automatic resnapshot is claimed.
