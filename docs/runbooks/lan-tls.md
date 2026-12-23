# Second-device setup over LAN TLS

Procedure for reaching the `synapbench serve` product API from a second device on the same LAN over TLS. It uses the accepted WP02 remote boundary in `BindMode::Lan` (introduced in runner contract version 14, current runner contract version 19, [ADR 0111](../adr/0111-wp05-service-lan-tls.md)). Everything below is a host procedure: run it against the real service, keep certificates and secret files outside the repository, and record the outcome separately from fixture evidence.

**Evidence boundary.** The automated slice evidence is loopback TLS with a synthetic self-signed certificate (`crates/synapbench-cli/tests/service_product_api.rs`). A real second device on the LAN, a real certificate and the MVP scenario are owner-executed live evidence and stay open until recorded.

## 1. Prerequisites

- The service host and the second device are on the same LAN; the service host has a stable LAN address (example `192.168.1.20`).
- A built `synapbench` binary with the `synapbench-report-worker` binary beside it (or pass `--worker <path>`), `openssl` and `curl` on the service host; `serve` resolves the report worker before it starts.
- A prepared project root directory (for example a copy of `fixtures/mvp/project-a`) containing the bound report `reports/test-report.json` and the cited source files; `--project-root` must be an existing directory.
- On the second device: `curl` and the copied certificate; sections 5–7 run there, sections 2–4 on the service host.
- Three secret files outside the repository: the one-time enrollment token file (generate it with `synapbench enrollment issue --token-file ~/.config/synapbench/enroll.token`; 16–512 printable characters, mode 0600), the owner re-authentication secret (same length and character rules) and the TLS private key. Restrict them (for example `chmod 600`); keep them outside the repository.
- At least one allowed browser origin, for example `https://192.168.1.20:8443` for the browser shell or API client on the LAN.

## 2. Generate the certificate (service host, outside the repository)

Use the LAN address as the subject alternative name so the second device verifies the host:

```bash
install -d -m 700 ~/.config/synapbench/tls
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 30 \
  -subj "/CN=synapbench-lan" \
  -addext "subjectAltName=IP:192.168.1.20,DNS:synapbench.local" \
  -keyout ~/.config/synapbench/tls/lan-key.pem \
  -out ~/.config/synapbench/tls/lan-cert.pem
chmod 600 ~/.config/synapbench/tls/lan-key.pem
```

## 3. Trust the certificate on the second device

Copy `lan-cert.pem` to the second device (for example `~/.config/synapbench/lan-cert.pem`, mode 644) and trust it there:

- `curl` and API clients: pass `--cacert ~/.config/synapbench/lan-cert.pem`.
- Browser: import the certificate into the device/browser trust store and open `https://192.168.1.20:8443` (the host must also match the certificate SAN).

An expired certificate is refused at service startup (`product API startup failed`), so renew before it expires.

## 4. Start the service with the LAN TLS pair

```bash
mkdir -p ~/.config/synapbench ~/.local/share/synapbench
synapbench enrollment issue --token-file ~/.config/synapbench/enroll.token
printf '%s' '<owner-reauth-secret>' > ~/.config/synapbench/owner.reauth
chmod 600 ~/.config/synapbench/owner.reauth
```

`enrollment issue` prints `{"token_file":"...","issued":true}` and never the token value; the file is created mode 0600 and an existing path is refused. Retrieve the token for the `X-Enrollment-Token` header with `synapbench enrollment show --token-file ~/.config/synapbench/enroll.token` (prints `{"token_file":"...","enrollment_token":"..."}`). To rotate the token after consumption or suspected leakage, stop the service, run `synapbench enrollment reissue --token-file ~/.config/synapbench/enroll.token` (atomic replacement, mode 0600) and start the service again; a running service keeps its startup token until restarted, and a running `--api-write` instance keeps the accepted `POST /api/v1/admin/device-enrollments` issuance route.

```bash
synapbench serve \
  --db ~/.local/share/synapbench/service.sqlite \
  --project project-a \
  --project-root ~/synapbench/project-a \
  --report reports/test-report.json \
  --base-url http://127.0.0.1:11500 \
  --model fixture-model --model-version 1 \
  --stop-file ~/.config/synapbench/service.stop \
  --api-addr 192.168.1.20:8443 \
  --api-allowed-origin https://192.168.1.20:8443 \
  --api-allowed-origin https://synapbench.local:8443 \
  --api-audit-db ~/.local/share/synapbench/audit.db \
  --api-enrollment-token-file ~/.config/synapbench/enroll.token \
  --api-owner-reauth-file ~/.config/synapbench/owner.reauth \
  --api-tls-cert ~/.config/synapbench/tls/lan-cert.pem \
  --api-tls-key ~/.config/synapbench/tls/lan-key.pem \
  --api-write
```

`--api-write` reaches the accepted write/control routes, the approval inbox and decision routes, the fresh owner re-authentication route, session revocation and device-enrollment issuance used in sections 6 and 7; without it the instance is read-only over the same TLS boundary and those routes answer `403 {"error":"route_not_allowed"}`. Drop the stop-file flag only if you stop the service another way. The first stdout line is the ready line: `{"contract_version":19,"kind":"product_api_ready","address":"192.168.1.20:8443"}`; because the TLS pair is set, reach it with `https://`.

Refused before startup: only one of `--api-tls-cert`/`--api-tls-key`, a certificate/key path that is unreadable, missing, a directory, a symlink, not a regular file, empty, control-character-bearing or over 1024 bytes (`invalid service input: api_tls`), the wildcard addresses `0.0.0.0`, `::` and the IPv4-mapped IPv6 form `::ffff:0.0.0.0` as well as multicast/broadcast addresses (`invalid service input: api_addr`) and an unparseable certificate, a mismatched certificate/key pair or an expired certificate (`product API startup failed`). A missing or unreadable path is already refused as `api_tls`. The PEM paths must be regular files: symlinked certificate layouts (for example certbot `live/` links or container secret mounts) are refused as `api_tls`, so copy the real files into place (mode 600 for the key).

## 5. Enroll the second device (one time)

```bash
curl --cacert ~/.config/synapbench/lan-cert.pem \
  -X POST https://192.168.1.20:8443/api/v1/auth/enroll \
  -H "X-Enrollment-Token: <enrollment-token>" \
  -H "X-Device-Name: second-device" \
  -H "Content-Length: 0"
```

A successful enrollment returns `200` with `session_id`, `cookie_value` and `csrf_token`, and it is the only response that sets the `Set-Cookie` header (`HttpOnly; Secure; SameSite=Strict`); later authenticated responses never clear or replace the session cookie. Keep the cookie value and CSRF token in memory only; the enrollment token is consumed by the first enrollment and a second attempt returns `401`. Without `--api-write` there is no token-issuance route: to enroll another device, reissue the token file with `synapbench enrollment reissue --token-file ~/.config/synapbench/enroll.token` and restart the service with it. On a `--api-write` instance a newly enrolled owner session with fresh re-authentication can issue one more one-time token: `POST /api/v1/admin/device-enrollments` with body `{}`, headers `Cookie`, `Origin` and `X-CSRF-Token`; it returns `200 {"enrollment_token":"..."}` and is audited with `issued_one_time_token`.

## 6. Log in, read and subscribe

All requests carry the session cookie `synapbench_session=<cookie_value>`; state-changing requests and stream subscriptions also carry `Origin: https://192.168.1.20:8443` and `X-CSRF-Token: <csrf_token>`. A same-origin browser stream subscription may omit `Origin` when it sends `Sec-Fetch-Site: same-origin` and the CSRF token.

```bash
COOKIE='synapbench_session=<cookie_value>'
CSRF='<csrf_token>'
ORIGIN='https://192.168.1.20:8443'

curl --cacert ~/.config/synapbench/lan-cert.pem \
  -H "Cookie: $COOKIE" https://192.168.1.20:8443/api/v1/projects/project-a/tasks
```

To replay a task stream, submit a task first (requires `--api-write` and a fresh re-authentication):

```bash
curl --cacert ~/.config/synapbench/lan-cert.pem -X POST \
  -H "Cookie: $COOKIE" -H "Origin: $ORIGIN" -H "X-CSRF-Token: $CSRF" \
  -H "Content-Type: application/json" \
  -d '{"password":"<owner-reauth-secret>"}' \
  https://192.168.1.20:8443/api/v1/auth/reauth

curl --cacert ~/.config/synapbench/lan-cert.pem -X POST \
  -H "Cookie: $COOKIE" -H "Origin: $ORIGIN" -H "X-CSRF-Token: $CSRF" \
  -H "Content-Type: application/json" \
  -d '{"task_id":"task-1","goal":"Read reports/test-report.json and cite the failing check."}' \
  https://192.168.1.20:8443/api/v1/projects/project-a/tasks

curl --cacert ~/.config/synapbench/lan-cert.pem -N \
  -H "Cookie: $COOKIE" -H "Origin: $ORIGIN" -H "X-CSRF-Token: $CSRF" \
  "https://192.168.1.20:8443/api/v1/projects/project-a/tasks/task-1/events"
```

The submission returns `201` with the nine-key task summary and records a `task_created` event; the required `goal` (1-512 characters, non-whitespace text, no Unicode Cc control characters or U+2028/U+2029 line/paragraph separators) is bound atomically to the task and its retained initial step-0 checkpoint at version 2, and its text stays out of responses, events and audit. A body without `goal`, with `null`, an empty or whitespace-only goal, an over-long goal, a control character or an unknown key returns `400 {"error":"invalid_body"}` with no task or checkpoint written. A submission carrying a valid `goal` is executed by the unchanged runner and needs a reachable provider route (`--base-url`). A legacy trusted-host goal-less stored task created directly through `Database::create_task` stays `queued` at version 1; the service loop reports non-fatal `busy` ticks with reason `goal_missing` without claiming or writing, so it never calls a provider, while its stored events remain replayable on the stream; that goal-less path is not reachable from the API. With `--api-write` the runner's one-time `read_test_report` approval stays pending until decided, so the task waits with wait reason `approval`: list it with `GET /api/v1/projects/project-a/approvals`, decide with `POST /api/v1/projects/project-a/approvals/<approval_id>/decision` and body `{"decision":"approve","expected_scope_hash":"<scope_hash>"}` inside the 120 s fresh-re-authentication window, then resume with `POST /api/v1/projects/project-a/tasks/task-1/control` and body `{"action":"resume","expected_version":<version>}`; the next tick completes the task with one report read. Starting the service with `--approve-read` approves the fresh pending request automatically instead. The event stream replays stored events with signed cursors, then follows live events until the session is revoked or the service shuts down. A malformed, tampered or future cursor answers `400 {"error":"invalid_cursor"}`, a cursor signed for another project or task answers `403 {"error":"cursor_binding_mismatch"}`; a cursor below the retention floor answers `409 {"error":"resync_required","min_seq":<floor>}` and an open stream emits an `event: resync` frame before closing.

## 7. Revoke the session and verify the refusals

Within the fresh re-authentication window (120 s):

```bash
curl --cacert ~/.config/synapbench/lan-cert.pem -X POST \
  -H "Cookie: $COOKIE" -H "Origin: $ORIGIN" -H "X-CSRF-Token: $CSRF" \
  -H "Content-Type: application/json" \
  -d '{"session_id":"<session_id>"}' \
  https://192.168.1.20:8443/api/v1/auth/revoke-session
```

Expected results:

- An active event stream of that session closes within its next poll cycle; the audit database records `session_revoked` / `stream_closed` with reason `session_inactive`.
- The revoked cookie is refused with `401` on the next request and a second stream subscription.
- A request without a session cookie (anonymous) is refused with `401`.
- A plaintext `http://` request to the TLS port receives a TLS alert and no HTTP response or data.
- A token or re-authentication secret never appears in the service database, audit database or stdout/stderr bytes.

## 8. Record the evidence

Record the second-device demonstration separately from fixtures: device, LAN address, certificate fingerprint and validity window, service invocation (without secret values), ready line, enrollment result, framed replay output, revocation closure and each refusal. Stop the service through the stop file (`touch ~/.config/synapbench/service.stop`, the `--stop-file` path of the invocation above) and record the summary line (`contract_version` `19`). Do not commit the certificate, private key or secret files.
