# WP13 · Evidence 17

[Previous](evidence-16.md) · [Index](../WP13-live-ui-dashboards-slices.md)

## Accepted slice — confirmed tool result in the live task stream

**Status: accepted 2026-12-26 under the standing owner approval with local fixture/gate evidence and passing implementation CI run [51971529922](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51971529922) on `bac0600` (commit-policy, checks, ui, desktop); WP13 closure remains proposed.** Part of [MVP task list](../../../mvp-task-list.md) item 6; WP13 and the MVP demonstration gate remain open. Decision: [ADR 0169](../../../adr/0169-wp13-live-confirmed-tool-result.md).

- **Objective:** an opened grouped effect entry with a confirmed event shows the report citation of that tool result, with loading, error and no-result states.
- **Non-goals:** no diffs, no other receipt shapes, no reconciled results, no event payload or schema change, no migration.
- **Allowed files:** `crates/impkeeper-storage/`, `crates/impkeeper-security/`, `crates/impkeeper-core/` and `crates/impkeeper-runtime/` (shared citation rules), contract version literals in tests and `scripts/mvp/`, `ui/` sources and tests, and documentation. Tools: local Rust and Node toolchains and Chromium.
- **Acceptance:** authorized read; anonymous, revoked and foreign-project denial; unknown and unconfirmed effect; unsupported and oversized receipt; redaction failure; read-only instance; UI unit and mocked-API Chromium checks with anchored scrolling intact.
- **Budget:** EUR 0, local fixtures only, no new dependency, no provider call.
- **Finding:** the service run has no producer of diffs. Showing diffs needs a tool that records them first; it is out of this slice.

**Local result (2026-12-26, before review):**

- Route, storage lookup, shared citation rules (`impkeeper_core::citation`) and the UI loading in `LiveEventList.tsx`. Product API contract 17, interface contract 43; no migration or schema change. `LIVE_PRODUCT_API_CONTRACT_VERSION` consumers and `scripts/mvp/` literals follow; the scripts were not run.
- `cargo fmt --check` and clippy with `-D warnings`: exit 0. `cargo test --workspace --all-targets --locked --no-fail-fast`: 1603 passed, 1 failed, exit 101. The failure is `approval_requests_are_bounded_reused_and_always_expire` in `extension_command.rs`: an approval lifetime read 599 seconds instead of 600. This slice changes only the product contract version literal in that file, not the failing test. That test binary then passed three times (15 of 15). The failing assertion raced a second boundary and is fixed in a separate test-only commit.
- From `ui/`: format check, lint, typecheck, unit tests (480 passed), flake policy (107 critical, 0 quarantined) and `test:e2e` (build, then 107 passed) exit 0.
- Review follow-up: route tests for foreign task and project results and for the 4096-byte bound (each fails under a matching mutant), a 15-second abort for a result request without an answer, fixed texts for client-side load failures and retry on reopening after a failure while closed.
- The browser check mocks the product API. No real `serve` process, physical device, screen reader or desktop smoke was run.
- **Independent review:** no blocking finding, two important (untested project/task SQL scoping; stale versions in `ui/README.md`) and minor ones; fixed in `95aec9c`. A pre-existing approval-lifetime test race was fixed in `bac0600`. These results supersede the first-run counts above.
- **Final local gates on `bac0600`:** fmt, clippy `-D warnings`, docs links and commit policy exit 0; `cargo test --workspace --all-targets --locked --no-fail-fast` 1604 passed, 0 failed; UI format, lint, typecheck exit 0, unit tests 484 passed, flake policy 107 critical and 0 quarantined, `test:e2e` 107 passed.
- **Not run:** `scripts/mvp/` against real providers, a manual real-`serve` check, physical device and screen-reader checks. Diffs remain open: the service run has no producer.

**Review and fixes (2026-12-26):** independent review found one blocking finding (late stream updates of the ended connection restored old events and could store a cursor), two important ones (a write with an unknown outcome was dropped silently; the interface contract bump was missing) and minor ones (write and load busy flags across connections). All are fixed, each code fix with a jsdom test that fails when the fix is removed.

- Final tree, exit 0: `npm run format:check`, `lint`, `typecheck`, `test` (494 passed), `policy:check` (108 critical, 0 quarantined), `build`, `test:e2e` (108 passed), `desktop:build`, `desktop:smoke`; `cargo fmt --check`, clippy with `-D warnings`, `cargo test --workspace --all-targets --locked` (1604 passed, 0 failed); `node scripts/live-browser-check.mjs` (26 checks); `gitleaks` on the staged change.

## Accepted slice — second-device view: ended session in the live UI

**Status: accepted 2026-12-26 under the standing owner approval**, with independent review and passing [implementation CI run 51979638996](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51979638996) on `50a0e92` (commit-policy, checks, ui, desktop); WP13 closure remains proposed. Decision: [ADR 0170](../../../adr/0170-wp13-live-ended-session.md). The evidence is fixture, mocked API and loopback real-process evidence; the owner's manual second-device check is open. Part of [MVP task list](../../../mvp-task-list.md) item 6; WP13 and the MVP demonstration gate remain open.

**What the second-device view already has** (paths relative to the repository root, lines at `0d17603`):

- Enrollment with a one-time token, project and device name: `ui/packages/design-system/src/components/LiveWorkspace.tsx:724-768` and `:2300-2385`; host and token procedure in the [second-device runbook](../../../runbooks/lan-tls.md).
- Fresh reauthentication, task selection, cursor replay and stored-cursor resume: `LiveWorkspace.tsx:785-830` and `:976-1055`, `ui/packages/design-system/src/live.ts:3726-3860`.
- Denial of anonymous and revoked clients and stream closure on revocation: `crates/impkeeper-security/src/remote.rs:1040-1085` and `:1412-1451`.
- One column without horizontal scroll on a phone width: `ui/apps/web/e2e/live-workspace.spec.ts:3124`.
- Recorded headless browser runs over LAN TLS: [WP15 evidence](../WP15/evidence-03.md#live-evidence--browser-reconnect-passed-2026-12-26).

**Gap:** sessions live in service memory for one hour (`remote.rs:362`, `:1315`), so expiry, revocation and a service restart all end a second device's session. The UI has no state for that: a `401` only marks the stream `failed` or one section's error, the CSRF token is kept, the task list and events already loaded stay on screen, and the way back is the `Disconnect` button, which also empties the stored goal draft (`LiveWorkspace.tsx:770-800`).

- **Objective:** when any authorized request of the connected live view answers `401 authentication required` or `401 session expired or revoked`, the view ends the session: it drops the CSRF token, secrets, pending confirmations and loaded data, returns to the connect form with the project kept and a visible explanation that a new one-time token is needed, and moves focus there. Stored composer and goal drafts stay; the stored cursor of the followed task is cleared as before; nothing is retried or resubmitted.
- **Non-goals:** no API, Rust, stored data or product API contract change; no session resume after a page reload (the CSRF token stays memory-only, so a reload still needs a new token); no token issuance in the UI; no polling, so an idle view with no followed task notices on its next request; no diffs, packaging or the owner's manual check. `403` refusals and `Disconnect` keep their behaviour.
- **Allowed files:** `ui/packages/design-system/src/`, `ui/apps/web/tests/`, `ui/apps/web/e2e/`, `ui/flake-policy.json`, `ui/README.md`, `scripts/live-browser-check.mjs`, interface contract documents and this package's documentation. Tools: local Rust and Node toolchains and Chromium.
- **Acceptance:** jsdom: stream, read and write `401` answers end the session; drafts survive re-enrollment and replay is complete; a stale `401` from an earlier connection is ignored. Chromium at 390 px with a mocked API: ended state, focus, no horizontal overflow, axe clean. Real `impkeeper serve` over loopback at phone width: restart ends the session visibly, a reissued token reconnects and replays all events. UI format, lint, typecheck, unit, policy, build and e2e gates and docs links pass. New tests fail without the change.
- **Budget:** maximum 4 agent-hours, EUR 0, local fixtures only, no provider call.

**Local result (2026-12-26, not yet reviewed, no CI):**

- `LiveWorkspace.tsx` sends every authorized request through one fetch wrapper that recognizes the two session refusals. Interface contract 44 and [ADR 0170](../../../adr/0170-wp13-live-ended-session.md); no API or Rust change.
- Against the unchanged component: 3 of the 70 live-workspace jsdom tests failed, the new Chromium test failed and `scripts/live-browser-check.mjs` failed after 18 checks. The stale-refusal test passes without the change; it guards the epoch check.
- With the change, from `ui/`, exit 0: `npm run format:check`, `lint`, `typecheck`, `test` (487 passed), `policy:check` (108 critical, 0 quarantined), `build`, `test:e2e` (108 passed). Docs links: 1 passed.
- Real process, loopback with the fixture provider: `node scripts/live-browser-check.mjs` passed 26 checks, including a restart that ends the session at 390 px and a reissued token that replays all 15 events. This is not live provider evidence.
- Not run: LAN TLS, a physical phone, screen reader, desktop smoke and the Rust workspace gates apart from docs links. Real revocation and one-hour expiry were not exercised against `serve`; the restart covers the `401 authentication required` path and the mocked tests the revoked label.

## Accepted slice — packaged web UI bundle

**Status: accepted 2026-12-26 under the standing owner approval; implementation CI run [51995863878](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51995863878) on `ff81b63` passed (all four jobs). WP13 and WP15 remain open.** [MVP task list](../../../mvp-task-list.md) item 6, "packaging the bundle"; decision [ADR 0174](../../../adr/0174-wp13-web-ui-bundle-package.md).

- **Objective:** one archive with the built web bundle that a service host can unpack and serve without Node or a checkout.
- **Allowed paths:** `scripts/package-ui.py`, `scripts/check-ui-package.py`, `.github/workflows/ci.yml`, `ui/THIRD_PARTY_NOTICES.md` and documentation. No crate, contract, schema or dependency change.
- **Budget:** 2 agent-hours, €0 external spend, local loopback only.
- **Acceptance:** two builds give equal archives; checksums match the unpacked files; licence texts are included; a real `impkeeper serve --api-ui-dir` serves every unpacked file unchanged; missing index, symlink and missing notice are refused.
- **Result (local, fixture-backed):** `python3 scripts/check-ui-package.py` passed all nine checks with 26 bundle files; archive about 1.86 MB. Independent review found the unlisted Vite/Rolldown helpers, packaging with missing licence texts, a possible hang of the check and packaging of files the service refuses; all are fixed. The refusal cases are manual runs, not CI. Manual negative runs exited 1 for a symlink in the bundle, a removed `index.html` and a changed dependency version. The first lockfile check found `scheduler` 0.28.0 shipped without a notice; the row is added.
- **Not covered:** signing, SBOM, binaries, systemd unit, distribution packages (WP15); cross-host byte equality; no browser run from the unpacked archive (the served bytes equal the build).

## Accepted slice — pair a phone from the web UI, device list and revocation

- **Status:** accepted under the standing owner approval (2026-12-27), commit `5f26933`, [CI run 52047268087](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52047268087) green (all four jobs). Basis: [Round 31](../../../round-31-decisions.md) Q341, Q342, Q344, Q345 (without its re-authentication clause, [Round 32](../../../round-32-decisions.md) Q347), [ADR 0173](../../../adr/0173-pairing-and-worker-node-identity.md), [ADR 0175](../../../adr/0175-wp02-worker-node-credential.md), [ADR 0176](../../../adr/0176-wp13-web-device-management.md).
- **Prerequisite:** met by the accepted [QR pairing](../WP02/evidence-04.md#accepted-slice--pair-a-phone-by-qr-code) and [worker pairing](../WP02/evidence-01.md#accepted-slice--pair-a-worker-node-by-code-identity-only) slices.
- **Objective:** a paired owner pairs a phone from the live view, sees every paired device and worker node, revokes any of them and confirms a waiting worker.
- **Non-goals:** issuing worker pairing codes from the browser, the code fallback for phones, renaming devices, passkeys, the Android app (WP16), any change to session lifetime.

### Shared contract (remote boundary contract 4, interface contract 48)

| Route | Read-only service | Behaviour |
|---|---|---|
| `GET /api/v1/admin/devices` | served | Unrevoked, unexpired devices and pending or confirmed workers, newest first, at most 100 of each with a truncation flag; marks the current device; reports whether pairing a phone and confirming are available |
| `POST /api/v1/admin/pairing-link` `{"project_id"}` | refused | Issues a QR pairing token as `impkeeper pair qr` does (600 s, replaces the previous unused one) and returns the QR module rows, origin and expiry, never the token or link as text |
| `POST /api/v1/admin/workers/confirm` `{"worker_id"}` | refused | Confirms one waiting worker; `409 not_waiting` otherwise |
| `POST /api/v1/admin/workers/revoke` `{"worker_id"}` | served | Revokes one worker |
| `POST /api/v1/auth/revoke-session` | served | Existing route, used for devices |

- Every route needs an owner session; `POST` needs the existing `X-CSRF-Token` and allowlisted `Origin`. A worker credential is refused.
- The link origin is the configured `--api-allowed-origin` entry matching the request's `Origin`, and must be `https`. `Host` and forwarded headers are never used.
- Pairing a phone needs the durable enrollment-token store (`503 source_unavailable` without it).
- Audit rows are metadata only: success of the list, link, confirm and worker revoke, and refusals for role, input, project, origin, store availability, worker state or unknown worker id. A `503` storage failure may leave only the `started` row or none; the existing `revoke-session` route records successful revocations only. Issuing a link and confirming a worker write their row first and do nothing when that fails.
- The paired device gets every configured project, so only a session holding all of them may issue a link.
- Page: a "Devices" card, loaded on demand. Revoking and confirming take two actions. The QR code disappears on expiry, on hiding and when the view disconnects.

### Allowed files and tools

- `crates/impkeeper-security/` (`remote.rs`, a new pairing-link module, `Cargo.toml` for the already used `qrcode` crate, tests), `crates/impkeeper-cli/src/pair.rs`, `Cargo.lock`, `ui/`, the security and interface contracts, `docs/runbooks/lan-tls.md`, ADR 0176 and indexes. Local tools and synthetic fixtures only.

### Acceptance

| Check | Proof |
|---|---|
| Link pairs once, replaces the previous one, expires | Route tests with an injected clock |
| Origin | `Host` has no influence; non-`https` and unlisted origins issue nothing |
| Owner, CSRF, origin, read-only, worker credential | Route tests including the fail-closed worker test |
| No leak | Token absent from audit rows and store bytes; response and page carry no token text |
| List, revoke, confirm | Route tests, Vitest and a Chromium spec with two-step confirmation and current-device mark |
| Accessibility | Axe and keyboard check in the Chromium spec, listed in `ui/flake-policy.json` |

### Budget

Cap of 4 agent-hours, €0 external spend, one independent review.

### Local result — 2026-12-27

- **Built:** the shared contract above, the "Devices" card and `scripts/devices-browser-check.mjs`.
- **Dependencies:** `qrcode` (already used by the CLI) added to `impkeeper-security`; new dev-dependency `rqrr` 0.11 (with `image`, `moxcms`, `pxfm`, `bytemuck`, `byteorder-lite` in `Cargo.lock`) decodes the returned QR modules in route tests. It is not part of the built binaries.
- **Independent review:** approved; all findings fixed: a refused device revoke shows the service's label and reloads the list after `404`/`409`; a route test refuses an allowlisted `http` origin; link issue requires every configured project; audit claims narrowed; `project_id` in the link audit detail; focus kept on the card after confirm and Hide; QR shown and expired announced; worker confirmation shows type and source address; `X-Device-Name` bounded and filtered, names isolated in `<bdi>`.
- **Gates (local):** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --workspace --all-targets --locked --no-fail-fast` (1658 passed, 0 failed, 0 ignored), `cargo deny check`, `docs_links`; UI format, lint, typecheck, Vitest (522 passed), flake policy, build and Playwright (112 passed); desktop release build and WebKitGTK smoke (192/192 checks, 0 axe violations, on the local Wayland session with `WEBKIT_DISABLE_DMABUF_RENDERER=1`; without it the run timed out without a report).
- **Real process (local only, not in CI, needs `zbarimg` and `openssl`):** `node scripts/devices-browser-check.mjs` against `impkeeper serve` over loopback TLS passed 9 checks: list with current device, link issue, QR decode, second browser paired, revoke, revoked browser refused.
- **Limits:** no real phone, LAN or two-machine check; worker confirmation in the browser is covered by route and mocked UI tests only; the test browser ignored certificate errors.
