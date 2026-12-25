# ADR 0161 — WP02 auth-failure lockout on enroll/reauth and enrollment behind the proxy/host allowlists

- Status: accepted 2026-12-25 under the standing owner approval with local fixture/real-process evidence and passing implementation CI run [51857053680](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51857053680) on `986762a` ([result](../packages/evidence/WP02-security-vault-slices.md#accepted-slice--auth-failure-lockout-on-enrollreauth-and-enrollment-behind-the-proxyhost-allowlists)).
- Decision scope: the WP02 remote boundary (`crates/impkeeper-security/src/remote.rs`) and the [security contract](../contracts/security-contracts.md) remote boundary contract (remote boundary contract version 2, `API_SCHEMA_VERSION = 1` unchanged). No migration, event type, route, crate or dependency.

## Context

The [WP15 live-path review](../packages/evidence/WP15-integration-release-slices.md) finding 3, verified in `remote.rs`:

1. `POST /api/v1/auth/enroll` (`handle_enroll`) and the `POST /api/v1/auth/reauth` branch of `route` never call `Shared::record_auth_failure` and never check lockout state. Only missing/invalid session cookies in `authenticate` feed the per-peer lockout (more than 10 failures in 60 s per peer -> `429 {"error":"too many authentication failures"}`). Any session holder can brute-force `owner_reauth_secret` through `/api/v1/auth/reauth` without rate limiting or lockout, unlocking approvals, emergency-stop release and route-scope writes; anyone can brute-force enrollment tokens through `/enroll` without lockout.
2. In `ReverseProxy` mode, `POST /api/v1/auth/enroll` is dispatched in `handle_connection` before `authenticate()` checks `trusted_proxies`/`allowed_hosts` (`proxy_host_allowed`), so an untrusted peer/host can reach enrollment directly without passing the proxy/host allowlist. Static web-UI assets already call `proxy_host_allowed` before serving.

## Decision

- Enrollment and re-authentication failures count in the same per-peer auth-failure lockout as session authentication, using the existing window/threshold semantics of `Shared::record_auth_failure` (more than 10 failures in the last 60 s per peer, fixed clock). The failure that crosses the threshold is already answered with the fixed `429 {"error":"too many authentication failures"}`, as in session authentication. From then on enroll and reauth are refused **before** any token comparison or secret check, so a correct token/secret during lockout is also refused (no oracle) and a locked-out request never consumes an enrollment token or creates a session. One lock is held across lockout check, comparison and failure record; without it parallel connections could all pass the check before the first failure is recorded.
- A failed enroll/reauth keeps its existing audit entry (`AuditAction::AuthFailure`, unchanged fixed reason `invalid_or_used_enrollment_token` / `reauth_failed`, metadata only); a locked-out refusal is audited with the new fixed reason `auth_lockout` (metadata only: no token, secret or canary). No secret is ever echoed.
- A successful enroll or reauth does not reset the peer's failure list: the per-peer window keeps counting failures until they age out of the 60 s window, so a success does not clear an attacker's earlier failures and cannot be used to reset the lockout (documented trade-off; the alternative would let a single success reset the counter and re-open brute forcing).
- In `ReverseProxy` mode (and any mode with host/proxy allowlists, i.e. whenever `proxy_host_allowed` is meaningful), `POST /api/v1/auth/enroll` passes the same `proxy_host_allowed` check as authenticated routes and static assets **before** the lockout check and before the token is looked at; a refusal uses the existing fixed host-refusal response `403 {"error":"host or proxy not allowed"}` with the existing audited blocked action reason `untrusted_proxy_or_host`, and leaves tokens and sessions unchanged. Plain loopback/LAN TLS/Unix-socket modes keep their current behaviour (direct peers allowed).
- The lockout state stays bounded: at most the 11 newest timestamps are kept per peer, expired entries and peers are removed, and at most 1024 peers are tracked. A full map never evicts a live entry, so cap pressure cannot lift a lockout; an untracked peer fails closed (`429`, enroll and reauth refused) until an entry expires.
- A refused anonymous enrollment is audited under the fixed target `/api/v1/auth/enroll`, never the caller's `Host`.
- `/health` and static web UI behaviour and session/CSRF token entropy (32 bytes of OS randomness each) stay unchanged.

## Consequences

- A peer that crosses the threshold is locked out for at most the remainder of its 60 s window; after the window elapses it can try again (no permanent ban, no new state on disk).
- The lockout is per direct peer address; in reverse-proxy mode the direct peer is the trusted proxy, so the lockout also applies per proxy and enrollment additionally requires the allowed Host.
- Existing tests that drive many anonymous failures from one peer can now cross the threshold; they are updated to the documented semantics.
- While 1024 peers have live failures, a new peer cannot enroll or re-authenticate for up to 60 s. This availability cost is accepted so that no lockout can be flushed. Enrollment and re-authentication are also serialized across peers.

## Rejected alternatives

- A separate lockout counter for enroll/reauth: it would double the state and let an attacker split attempts across two counters; one shared per-peer counter is simpler and stricter.
- Resetting the failure list on success: a correct guess would clear the lockout evidence and the counter, re-opening unlimited brute force; failures persist until they age out.
- A permanent or long ban list: needs durable state and a migration for no added protection within the 60 s window model; the sliding window already bounds the lockout.
- Rate limiting enroll/reauth per session instead of per peer: enrollment is anonymous (no session yet), so the peer address is the only available key.
