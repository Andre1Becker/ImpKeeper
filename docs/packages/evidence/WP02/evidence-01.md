# WP02 · Evidence 01

[Index](../WP02-security-vault-slices.md) · [Next](evidence-02.md)

## Accepted slice — pair a worker node by code (identity only)

- **Status:** accepted under the standing owner approval (2026-12-27). [Implementation CI 52039853626](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52039853626) on `724713b` passed commit-policy, checks, UI and desktop. Fixture evidence only; no two-machine LAN check. Basis: [Round 31](../../../round-31-decisions.md) Q343, Q344, Q345 (without its re-authentication clause, [Round 32](../../../round-32-decisions.md) Q347) and Q346, [ADR 0173](../../../adr/0173-pairing-and-worker-node-identity.md), [ADR 0175](../../../adr/0175-wp02-worker-node-credential.md).
- **Objective:** the operator prints a short code on the server, enters it on another machine after comparing the server certificate fingerprint, confirms the waiting worker on the server, and that machine can then report its status and nothing else.
- **Non-goals:** remote execution, a web UI (slice 4), web API routes for confirming or listing workers, the code fallback for phones (open, needs the UI), mutual TLS, certificate distribution.

### Shared contract (agree before parallel work)

- Code: eight Crockford Base32 characters shown as `XXXX-XXXX`, read case-insensitively with or without the hyphen; single use, 600 seconds, one active code (a new one replaces it), invalidated by the fifth wrong code presented, whoever sent it. Only its hash is stored.
- Server commands: `impkeeper pair code --session-store <path> --tls-cert <pem> --audit-db <path>` prints the code, its expiry and the SHA-256 fingerprint of the served certificate. `impkeeper pair pending --session-store <path>` lists waiting workers with name, type and source address. `impkeeper pair confirm --session-store <path> --worker <id> --audit-db <path>` confirms one. A waiting request lapses after 600 seconds.
- Device list: `enrollment devices` also lists workers; `enrollment revoke --session <id>` also accepts a worker id; `enrollment contain` also revokes every worker and the active code.
- Routes: `POST /api/v1/worker/pair` (header `X-Pairing-Code`, body `{"name","type"}`) returns a worker id and a `worker-` credential in a waiting state. `POST /api/v1/worker/status` (`Authorization: Bearer`, body `{"status": "idle"|"busy"|"error"}`) is the only route the credential opens, and only after confirmation. Both use the existing proxy/host allowlist and per-peer lockout; a known worker credential is looked up before the lockout.
- Identity: workers live in their own tables of the session store file. No owner route reads them, so the credential is refused everywhere else.
- Worker commands: `impkeeper worker pair --url <https-origin> --name <text> --type <word> --state <path>` shows the received fingerprint, waits for `yes`, then reads the code from standard input and writes a mode-0600 state file. `impkeeper worker status --state <path> --status <word>` uses only the pinned certificate.
- Audit: rows for code issue, every pairing attempt, confirm, revoke and containment; `pair qr --audit-db <path>` (optional) records QR issuance. Accepted status reports are not audited.

### Allowed files and tools

- `crates/impkeeper-security/src/` (`remote.rs`, `session_store.rs`, `certificate.rs`, new worker modules), `crates/impkeeper-cli/src/` (`main.rs`, `pair.rs`, `enrollment.rs`, a new `worker.rs`) and tests.
- Security and runner operator contracts, `docs/runbooks/lan-tls.md`, ADR 0175. No new third-party dependency. Local tools and synthetic fixtures only.

### Acceptance

| Check | Proof |
|---|---|
| Code form, single use, expiry, replacement, five wrong codes | Store tests with an injected clock; route tests for the wire answers |
| Pending until confirmed | Status is refused before confirmation and accepted after it |
| No owner rights | The credential is tried as cookie, CSRF, enrollment and bearer header on every owner route, read-only and write-capable: all refused, no state change |
| Revocation and containment | Status is refused after `enrollment revoke` and `contain` |
| Certificate pinning | Real-process test: the worker refuses another certificate and sends no code or credential to it; declining the fingerprint sends nothing |
| Audit and leaks | Rows exist for issue, attempts, confirm and revoke; code and credential absent from audit rows and store bytes |

### Budget

Cap of 3 agent-hours, €0 external spend, one independent review.

### Carried forward and risks

- Anyone who can reach the server can use up an active code (accepted in Q343).
- Behind a reverse proxy the shown source address is the proxy's and the pinned certificate is the proxy's.
- A changed certificate requires pairing again (Q346).
- Residual risk: a reader of the session store can brute-force the 40-bit code from its unsalted hash within the 10 minutes ([ADR 0175](../../../adr/0175-wp02-worker-node-credential.md)).

### Local result — 2026-12-27

- **Built:** the shared contract above (`pair code|pending|confirm`, `worker pair|status`, the two worker routes, worker tables, pinned client, device-list, revoke and containment integration).
- **Independent review:** approved with one important and seven minor findings, all fixed: the operator confirms only the id the worker printed; a known credential is looked up before the lockout; the state file is created before the code is spent and must be owner-only to be read; the client has a connect timeout and an overall deadline; worker table definitions are checked; the offline brute-force risk is documented; tests added for proxy/host and query-string refusal and for a confirmed worker after containment.
- **Gates (local):** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --all-targets --locked --no-fail-fast` (1649 passed, 0 failed, 0 ignored, 122 targets), `cargo deny check`, `docs_links` and `git diff --check` passed. No UI change, so no UI gates.
- **Limits:** loopback fixtures only; no two-machine or live LAN check. The connect timeout does not cover host name resolution. The phone code fallback and web confirmation stay open.

## Slice — trusted-host emergency-stop release grant check

**Status: accepted under standing owner approval with fixture evidence and passing implementation CI [51944130385](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51944130385) on `e1e0a1f` (`commit-policy`, `checks`, `ui`, `desktop`).** No live-evidence gate is closed.

- **Scope:** close the trusted-host part of [ADR 0166](../../../adr/0166-wp02-emergency-release-grant-check.md) under the standing owner approval. Require the caller to explicitly supply the broker or declare a brokerless deployment. Reuse the Product API's broker revocation rule before durable release.
- **Allowed paths and tools:** orchestrator stop implementation and tests, its Rust call sites, orchestrator contract version and references, ADR 0166, WP02 brief/evidence and status indexes. Use local Rust/SQLite fixtures, repository gates, independent review and existing CI. No schema, HTTP API, UI, provider calls or paid spend. Budget: one slice, up to 60 minutes and zero provider-test spend.
- **Acceptance:** a durable revoke failure blocks a current release and leaves stop state and history intact; repairing the store permits a retry. Old and future-dated temporary grants are revoked; valid post-stop and permanent grants survive. Inactive and stale requests leave grants unchanged. Existing brokerless and Product API fixture paths keep their behavior.
- **Result (fixture evidence):** orchestrator contract 41 requires an explicit broker argument. The host checks the active stop/version before consulting the broker and retries temporary-grant revocation before storage release. The regression initially failed on the old path because release returned success with the stop inactive and the task selected despite the SQLite fault. With the fix, failed revocation and unavailable grant listing preserve the stop state and history; the retry revokes pre-stop and future-dated temporary grants but preserves valid post-stop and permanent grants.
- **Independent review:** approved the guard, its error ordering and the call-site migration; found a stale CLI drift-stagnation fixture version. Updated the fixture and verified it in the final suite. Documented the raw storage bypass, the host audit difference and the remaining cross-store races in ADR 0166.
- **Local gates:** `cargo test --workspace --all-targets --locked --no-fail-fast` (120 suites, 1,587 passed, zero failed or ignored, including 9 emergency-stop tests, 44 CLI orchestrator fixtures and the Product API grant-revocation test). Formatting, strict workspace Clippy, locked release build, Cargo Deny, Gitleaks candidate-diff scan, and `git diff --check` passed. No live evidence collected; the stores are separate and trusted hosts must supply the correct one.

## Accepted slice — auth-failure lockout on enroll/reauth and enrollment behind the proxy/host allowlists

**Status: accepted 2026-12-25 under the standing owner approval with local fixture/real-process evidence and passing implementation remote CI run [51857053680](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51857053680) on `986762a` (commit-policy, checks, ui and desktop); WP02 closure, live evidence and Gate E remain open.** This fixes finding 3 of the [WP15 live-path review](../WP15-integration-release-slices.md) and the matching [MVP task list](../../../mvp-task-list.md) fix slice. Decisions are in [ADR 0161](../../../adr/0161-wp02-auth-lockout-enroll-order.md). Reviewer: owner for scope and budget (standing approval); independent review before acceptance.

- **Objective:** `POST /api/v1/auth/enroll` and `POST /api/v1/auth/reauth` count in the same per-peer auth-failure lockout as session authentication (more than 10 failures in 60 s per peer, fixed `429 {"error":"too many authentication failures"}`, refused before any token/secret check, locked-out requests never consume a token or create a session, locked-out refusals audited `auth_failure` with the fixed reason `auth_lockout`), and in `ReverseProxy` mode enrollment passes `proxy_host_allowed` before the lockout check and before the token is looked at (fixed `403 {"error":"host or proxy not allowed"}` with the audited `untrusted_proxy_or_host` reason, tokens/sessions unchanged).
- **Reproduced:** before this slice `handle_enroll` and the reauth branch never recorded an authentication failure, and the enroll dispatch in `handle_connection` preceded the `proxy_host_allowed` check that `authenticate` and the static-asset path apply. The failing runs are listed under the implementation result below.
- **Contract:** remote boundary contract 2 in the [security contract](../../../contracts/security-contracts.md) (ADR 0161). This slice changes no `API_SCHEMA_VERSION` (1), database schema, product API contract, runner contract or dependency, and no product API route or response shape, so `docs/contracts/product-api-contracts.md` and the WP13 evidence file are untouched by it.
- **Allowed paths:** `crates/impkeeper-security/src/remote.rs` and its tests, `crates/impkeeper-security/tests/` and `crates/impkeeper-cli/` only if a real-process route test is needed, the security contract remote boundary section, ADR 0161 + ADR index, this evidence file, the WP02 brief, `docs/packages/evidence/WP15-integration-release-slices.md` (finding-3 status line only), `docs/mvp-task-list.md` (Next fix slices), `docs/roadmap.md` (WP02 row). No `ui/`, no schema change, no new dependency, no live provider call.
- **Acceptance (fixture-backed, fixed clock, no sleeps, no live call):**
  1. Tests that fail on the unmodified code for the right reason: 11 wrong `/api/v1/auth/reauth` secrets from one peer with a valid session -> the 11th returns 429 and a subsequent correct secret from that peer is still refused; a second peer is unaffected; after the window elapses the peer can try again (positive control: a correct secret succeeds when not locked). Repeated invalid `/api/v1/auth/enroll` tokens from one peer -> the 11th returns 429; a locked-out request with the correct valid token is refused without consuming it (the token still works from an unlocked peer afterwards). ReverseProxy mode: an untrusted peer or a non-allowed `Host` cannot reach `/api/v1/auth/enroll` (refused, token not consumed, no session created); a trusted proxy with an allowed `Host` succeeds.
  2. A failed attempt consumes no tokens and creates no sessions; the lockout state is bounded (stale peers pruned, hard cap; tested).
  3. Audit entries: fixed reasons, metadata only; positive control that a canary in a wrong token/secret appears in no audit row and no response body.
  4. Existing remote boundary tests stay green or are updated to the documented semantics; all workspace gates pass.
- **Budget:** maximum four agent-hours, EUR 0, local fixtures and disposable SQLite only; no live call, no network, no UI.
- **Carried forward:** the other WP15 live-path findings (quota-wake retry, resume binding, emergency-stop grant revocation, redactor registration of decrypted keys, usage-report canary, approval survival), the passkey amendment (WP16), the owner live demonstration.

### Implementation result (2026-12-25, local)

- **Changed:** `crates/impkeeper-security/src/remote.rs`: enroll and reauth record failures, answer the threshold-crossing failure with the fixed 429 and refuse a locked-out peer before any comparison (`auth_lockout`); one lock serializes check, comparison and record; reverse-proxy enrollment passes `proxy_host_allowed` first and audits a refusal under the fixed target `/api/v1/auth/enroll`; the failure state keeps at most 11 timestamps per peer and 1024 peers, never evicts a live entry and denies an untracked peer while full. Also the security contract paragraph and ADR 0161.
- **Review fixes:** an independent code-reading review of the first implementation reported eight findings (threshold response, lockout flush at the peer cap, `Host` in the audit target, unbounded per-peer list, weakened tests, missing evidence, test gaps, contract wording). All were addressed. The literal `Set-Cookie: ***` assertion it named had been introduced by the first implementation in place of an assertion for an empty cookie value; both forms could not fail, and it is now a plain no-`Set-Cookie` check. The serialization of parallel attempts was added during the fix pass.
- **Tests (`remote::tests`):** `reauth_failures_lock_the_peer_out_and_a_correct_secret_is_refused_while_locked`, `enroll_failures_lock_the_peer_and_a_locked_correct_token_is_not_consumed`, `enroll_reauth_and_session_failures_share_one_counter_that_success_keeps`, `enroll_lockout_protects_the_durable_token_store_until_the_window_ends`, `parallel_wrong_secrets_cannot_outrun_the_lockout`, `the_per_peer_failure_list_stays_bounded_while_locked_out`, `auth_failure_map_is_bounded_and_prunes_stale_peers`, `canary_in_a_wrong_token_or_secret_never_reaches_audit_or_response`, `reverse_proxy_enroll_requires_trusted_proxy_and_allowed_host_before_the_token`, `reverse_proxy_headers_are_honored_only_from_trusted_proxy_and_allowed_host` (now also a live session from an untrusted peer). Real process (`service_product_api.rs`): `cli_serve_api_reverse_proxy_refuses_enrollment_from_untrusted_peer_and_grants_nothing`.
- **Red before green:** the final tests run against the production code of the proposal base (plus a test-only lock field, cap constant and lockout helper so they compile) failed in all ten `remote::tests` listed above (for example untrusted-peer enrollment answered 200, 32 of 32 parallel wrong secrets were compared, stale peers stayed in the map), and the real-process test got 200 instead of 403. Against the first implementation (plus the lock field) seven of them failed: 401 on the 11th failure, the map cleared at the cap (12 entries instead of 1024), a 100-entry peer list, a caller-chosen audit target and 12 comparisons for 32 parallel attempts. The canary, durable-store and reverse-proxy header tests passed there; they close coverage gaps.
- **Mutation checks:** with the serialization lock removed, the parallel test failed in 9 of 10 runs (with it, 0 of 30 failed). The seeded-session assertion is green on the base code, so it was checked by mutation: skipping the host check for an allowed `Host` made the untrusted session's reauth answer 200 and failed the test.
- **Local gates (exit 0 each):** `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`; `cargo test --workspace --all-targets --locked --no-fail-fast` (120 test binaries, 1536 passed, 0 failed, 0 ignored); `cargo build --workspace --release --locked`; `cargo deny check` (advisories, bans, licenses, sources ok). `gitleaks` over tracked and non-ignored files, the `docs_links` test and `git diff --check` run on the final tree before the commit.
- **Evidence boundary:** fixtures with a fixed clock and disposable SQLite, plus one local real-process test over loopback. No live provider, real reverse proxy or remote peer; the untrusted peer is simulated by configuring a different trusted-proxy address.
- **Remote CI:** proposal run [51848142627](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51848142627) on `298c3d9` passed; implementation run [51857053680](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51857053680) on `986762a` passed all four jobs (commit-policy, checks, ui and desktop); acceptance-commit run [51858805900](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51858805900) on `9d48f53` passed all four jobs (commit-policy, checks, ui and desktop).
- **Owner acceptance:** under the standing owner approval recorded in [AGENTS.md](../../../../AGENTS.md) on 2026-12-18 this slice is accepted 2026-12-25 based on the recorded local fixture/real-process evidence and passing implementation CI; the owner live demonstration stays open.

## Accepted slice — emergency-stop release repeats the grant revocation

**Status: accepted 2026-12-26 under the standing owner approval with local fixture/real-process evidence, independent review and implementation CI run [51938820353](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51938820353) on `2bf55a4` (all four jobs green); live evidence, WP02 closure and Gate E remain open.** Decisions are in [ADR 0166](../../../adr/0166-wp02-emergency-release-grant-check.md).

- **Objective:** with a provider route and `--api-write`, `POST /api/v1/emergency-stop/release` cannot release while temporary grants issued up to the activation are still active.
- **Allowed paths:** `crates/impkeeper-security/src/` (`broker.rs`, `product_api.rs`), `crates/impkeeper-cli/tests/provider_route.rs`, the product API contract, ADR 0162/0166 and index, this file, the WP02 brief, the MVP task list and the WP02 roadmap row.
- **Named test:** `serve_product_api_emergency_stop_release_checks_grant_revocation`: a failed activation revocation, then a refused release with unchanged stop state, then a successful release that leaves a later grant usable.
- **Red before green (local):** the test failed without the release check (`200` instead of `503`) and with a mutation that revokes every temporary grant at release (the later grant was revoked). Independent review found no blocker and two important points (future-dated grants survived; the boundary and the stale-version guard were untested), both fixed.
- **Local gates (all exit 0):** fmt, clippy `-D warnings`, workspace tests (120 suites, 1587 passed, 0 failed), release build, `cargo deny check`, `git diff --check`, gitleaks over `docs` and `crates`. After the rebase onto `1f7b666` only `docs_links` and the `impkeeper-security` tests were rerun locally; CI covered the rebased tree. UI gates were not run locally (no UI change).
- **Budget:** maximum two agent-hours, EUR 0, local fixtures and disposable SQLite only.
- **Open:** the trusted-host release path, live evidence, approvals surviving a stop outside the decision and pin routes.
