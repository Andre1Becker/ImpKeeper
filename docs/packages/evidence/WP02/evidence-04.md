# WP02 · Evidence 04

[Previous](evidence-03.md) · [Index](../WP02-security-vault-slices.md)

## Status history

Archived 2026-12-26 (brief status before the cleanup):

- Status: complete — implementation, local acceptance checks and remote CI (runs 49887301812 and 49887870849) complete; owner accepted the results on 2026-12-16. Open remainder: independent security review (Gate E); WP16 passkey amendment not started; Round 22 Q278 data classes and disclosure profiles (with WP03) not implemented. Post-closure: the [Accepted slice — operator vault and provider-consent seeding commands (fixture-backed)](evidence-02.md#accepted-slice--operator-vault-and-provider-consent-seeding-commands-fixture-backed) ([MVP task list](../../../mvp-task-list.md) item 12, first bullet) is accepted 2026-12-24 under the standing owner approval; implementation CI run [51551701887](https://github.com/Andre1Becker/SynapBench/actions/runs/51551701887) on `2426112` passed (commit-policy, ui, desktop and checks jobs all succeeded); acceptance-commit CI run [51553802592](https://github.com/Andre1Becker/SynapBench/actions/runs/51553802592) on `5fdcbf5` passed (commit-policy, ui, desktop and checks jobs all succeeded). Post-closure slice [auth-failure lockout on enroll/reauth and enrollment behind the proxy/host allowlists](evidence-01.md#accepted-slice--auth-failure-lockout-on-enrollreauth-and-enrollment-behind-the-proxyhost-allowlists) (WP15 live-path finding 3, ADR 0161, remote boundary contract 2) is accepted 2026-12-25 under the standing owner approval with passing implementation CI run [51857053680](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51857053680) on `986762a`. Also current: [product API emergency stop revokes temporary broker grants](evidence-02.md#accepted-slice--product-api-emergency-stop-revokes-temporary-broker-grants) (WP15 live-path finding 4, ADR 0162, product API contract 15, interface contract 39) is accepted 2026-12-25 under the standing owner approval with passing implementation CI run [51859552204](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51859552204) on `551b4b4`.

## Accepted slice — pair a phone by QR code

- **Status:** accepted under the standing owner approval (2026-12-27) after independent review, with fixture evidence and passing [implementation CI 52031066332](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52031066332) on `dfaeb4d` (`commit-policy`, `checks`, `ui`, `desktop`). Phone check open; no live-evidence gate is closed. Basis: [Round 31](../../../round-31-decisions.md) Q341, Q342, Q345 (without its re-authentication clause, [Round 32](../../../round-32-decisions.md) Q347) and [ADR 0173](../../../adr/0173-pairing-and-worker-node-identity.md).
- **Prerequisite:** met by the durable paired-device sessions of [ADR 0172](../../../adr/0172-remove-reauth-durable-device-sessions.md), once their CI run passed.
- **Objective:** the operator runs one command on the server, scans the printed QR code with the phone camera, and the phone browser opens the live view already paired as an owner device.
- **Non-goals:** pairing codes, worker nodes, a "Pair a phone" button in the web UI, a device list, passkeys, the Android app (WP16), certificate distribution or trust, any change to session lifetime.

### Shared contract (agree before parallel work)

- Command: `impkeeper pair qr --token-store <path> --url <https-origin> --project <id>`. It prints the QR code and the expiry time to the terminal. It refuses a non-HTTPS URL, a URL with path, query, fragment or user info, and a store path that fails the existing store rules. The token is printed only inside the QR code.
- Link: `<origin>/?live=1&project=<id>#pair=<token>`. The token has the existing `enroll-` format with 32 random bytes.
- Store: the token is pending in the existing enrollment-token store with an expiry of 10 minutes, kept in an additional table so the accepted table schema stays unchanged. Only the hash is stored. A new QR code revokes the previous unused one.
- Service: `serve` needs `--api-enrollment-token-store` on the same file. `POST /api/v1/auth/enroll` accepts the token once and refuses it after expiry with the existing fixed `401`, lockout and audit behaviour. No new route.
- Page: reads `#pair=`, removes it with `history.replaceState` before any request, enrolls with `X-Enrollment-Token` and a device name. A browser that already has a valid session keeps it and leaves the token unused.
- The 10-minute expiry for QR tokens is set by this brief; Q342 only says "short".

### Allowed files and tools

- `crates/impkeeper-security/src/enrollment_store.rs`, `remote.rs`; `crates/impkeeper-cli/src/main.rs`, a new `pair.rs` and tests; the live view and its tests under `ui/`.
- Affected contract documents and version constants, `docs/runbooks/lan-tls.md`, one new ADR if a trade-off is not covered by ADR 0173.
- One new Rust crate for QR rendering, linked into the binary (no new runtime dependency, ADR 0011); it must pass `cargo deny`. Local tools and synthetic fixtures only.

### Acceptance

| Check | Proof |
|---|---|
| Valid link pairs once | Real-process test: enroll succeeds, the second use gets `401` |
| Expiry and replacement | Injected clock or seeded store: expired and replaced tokens get `401` |
| Restart | A pending, unexpired token works after a service restart; a used one does not |
| No leak | Token absent from stdout text apart from the QR code, from audit rows, service output and database bytes |
| Fragment handling | Browser test: fragment gone before the first request; token only in `X-Enrollment-Token`; not in local storage |
| QR readable | Decode the rendered matrix in a test and compare it with the link |
| Phone check | Owner scans with a real phone over LAN TLS; recorded separately from fixtures, not a condition for fixture acceptance |

### Budget

Cap of 3 agent-hours, €0 external spend, one independent review.

### Carried forward and risks

- The phone must already trust the server certificate ([runbook section 3](../../../runbooks/lan-tls.md)); otherwise the browser shows a warning. Scanning does not solve this.
- The link can reach browser history before the fragment is removed (accepted in Q342).
- Follow-up: `impkeeper pair qr` issues a token without writing an audit row (the web issuance route writes `enrollment_issued`).

### Result (fixture evidence)

- `impkeeper pair qr`, the `enrollment_token_expiry` table and the live view's `#pair=` handling; interface contract 47. Runner and product API versions are unchanged: no route or service output changed.
- New dependencies: `qrcode` 0.15 (binary), `rqrr` 0.11 (tests only), `jiff` feature `tz-system` for the local expiry time.
- Proof: valid link, replacement, expiry, restart and leak rows — `cli_pair_qr_token_pairs_once_survives_restart_and_leaks_nowhere` and the store tests `qr_tokens_*`; QR readable — the same CLI test decodes the printed characters; fragment handling — the Vitest group `QR pairing link` and the Chromium spec "a QR pairing link pairs the browser and leaves no token behind" (listed critical in `ui/flake-policy.json`).
- **Phone check: open.** The owner has not run it.
- Independent review: approved with findings I1, I2 and m1-m5 (runbook flag and upgrade order, second scan in an open tab, lifetime and stale-cookie tests, non-token pairing errors, missing audit row recorded as a follow-up, ADR status); all fixed.
- Local gates on the corrected candidate: `cargo fmt --check`, Clippy (`--all-targets --all-features -D warnings`), `cargo test --workspace --all-targets --locked --no-fail-fast` 1634 passed / 0 failed, `cargo deny check`; UI format, lint, typecheck, Vitest 513 passed, flake policy, build and Chromium Playwright 111 passed; `docs_links`. Fixture evidence only.

- Next: pairing code with owner confirmation and worker-node identity (Q343–Q346), then the web UI button and device list.
