# 2e — Deployment and privacy prototype

**Question (Given/When/Then).** Given the four setup modes (local, LAN, private network, HTTPS reverse proxy), when the fixture daemon is configured/started and accessed by anonymous, enrolled, revoked, expired and proxy-spoofed clients, then remote modes without explicit selection/TLS must be refused, protected endpoints must deny anonymous access, enrollment must require a one-time token, revocation must terminate active streams, critical actions must require fresh reauthentication, spoofed proxy headers must not grant remote status, and the daemon must make no unexpected outbound connections.

**Scope.** F6-style local fixture only: generated test certificate (self-signed, CN=localhost, SAN IP 127.0.0.1), loopback TCP or unix socket, synthetic enrollment tokens, in-process fake clock for expiry, Python audit hook for outbound `socket.connect`/`getaddrinfo` in server threads. **Real second-device verification over a network is deferred to the MVP gate** as required by the work plan.

**Files.**

- `daemon.py` — config validation/refusals, HTTP/TLS/unix-socket fixture server, auth middleware, enrollment, revocation, reauth, SSE stream, transport/proxy resolution.
- `run_tests.py` — exercises all four modes and refusals; writes `observed-results.json`.

## Run

```bash
cd spikes/2e-deployment-privacy
python3 run_tests.py
```

## Observed results — 2026-12-16

```
PASS mode_refusals
PASS mode_local_unix_socket
PASS mode_lan_tls_auth_revocation_expiry
PASS mode_private_network_tls_auth
PASS mode_https_reverse_proxy_header_trust
PASS outbound_traffic_zero

All 7 checks passed. Results written to .../observed-results.json
```

Details:

| Check | Observed |
|---|---|
| Mode refusals | `lan` without explicit selection → `network_mode_not_selected`; missing TLS/cert file → `tls_required`; wildcard bind `0.0.0.0` → `wildcard_bind_refused`; proxy without trusted proxy → `trusted_proxy_required`; proxy non-loopback bind → `proxy_bind_must_be_loopback`; local without socket → `local_socket_required`; expired cert (simulated future clock) → `tls_cert_expired` |
| Local mode | unix socket mode `0o600`; anonymous `/tasks` and `/control/stop` → 401; `/healthz` 200 data-free; enrollment without/wrong/used token → 403; first enrollment owner role; authenticated `/tasks` 200; `/policy` without reauth header → 403; with fresh reauth token → 200 |
| LAN mode | plaintext HTTP to TLS port returned no HTTP bytes/`ok`; HTTPS with test CA → 200 healthz, anonymous `/tasks` 401; one-time enrollment for owner+member, reused token 403; member admin revoke 403; owner revoke of member closed the open SSE stream within the 2.5 s window and new member requests got 401 while owner stayed 200; advancing fake clock 5000 s expired the owner session → 401 |
| Private network mode | explicit selection + TLS; anonymous 401; owner enrollment and authenticated `/tasks` 200 |
| HTTPS reverse proxy mode | bound to loopback; trusted proxy `127.0.0.1` + allowlisted `Host: bench.local` + `X-Forwarded-Proto: https` → `remote: true, scheme: https`; untrusted peer `10.0.0.9` with identical headers → ignored (`remote: false, scheme: http`); trusted proxy with non-allowlisted host → ignored |
| Outbound audit | zero `socket.connect`/`getaddrinfo` events from server threads across all modes |

## Verdict: VALIDATED (loopback fixture scope)

### What worked
- Startup validation failed closed for missing network selection, missing/invalid/expired TLS, wildcard binds, untrusted proxy config and non-loopback proxy bind.
- Deny-by-default auth protected REST/control/SSE endpoints; health check only returned `{"ok":true}`.
- One-time enrollment tokens, owner/member roles, per-device revocation terminating an active SSE stream, session expiry with fake clock, and critical-action reauth all behaved as intended.
- Proxy headers were only honoured for allowlisted trusted peers and hosts; the daemon made no outbound connections.

### What didn't / limits
- Only loopback and unix-socket fixture traffic was exercised; real second-device access, real network interfaces, real TPM/Secret Service keys and production certificate chains are deferred to MVP/WP15.
- The audit hook covers Python-level connects and DNS lookups; it is not a kernel-level egress proof.
- Critical reauthentication is modeled by an issued reauth token; the real product needs owner reauthentication factors/step-up policy.

### Recommendation for the real build
- Implement the same fail-closed mode validation and explicit interface selection in the Rust service; default to loopback/unix socket; refuse remote startup without valid TLS and explicit network selection.
- Enforce server-side sessions per device with revocation checked per request and on active streams; require step-up reauth for critical actions.
- Maintain a trusted-proxy allowlist and ignore forwarded headers from any other peer; add an end-to-end second-device TLS test at the MVP gate and independent boundary review at WP15.
