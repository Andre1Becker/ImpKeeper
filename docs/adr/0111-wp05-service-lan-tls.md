# ADR 0111 — WP05 LAN TLS product-API exposure in the service

- Status: implemented under the standing owner approval; independently reviewed and locally verified; implementation CI pending
- Decision scope: the all-or-none LAN TLS API-group flags and their validation in `synapbench serve` (`crates/synapbench-cli/src/serve.rs`), the `BindMode::Lan` `RemoteConfig` wiring over the accepted WP02 remote boundary plus the refined wildcard check (`0.0.0.0`, `::` and `::ffff:0.0.0.0`) in `crates/synapbench-security/src/remote.rs`, [runner contract](../contracts/runner-contracts.md) version 14 (`RUNNER_CONTRACT_VERSION = 14`), the second-device setup runbook `docs/runbooks/lan-tls.md` and the CLI service tests; product API contract version 5, `API_SCHEMA_VERSION = 1`, `CURSOR_VERSION = 1`, orchestrator contract 37 and schema 32 unchanged

## Context

The WP02 remote boundary already implements the LAN TLS mode (`BindMode::Lan` with a configured `TlsConfig { cert_pem, key_pem }`), certificate validity checks at startup, refusal of the wildcard bind without explicit configuration, one-time device enrollment, sessions with `Secure` cookies over TLS, session revocation that closes active event streams and anonymous/revoked/plaintext refusals. `synapbench serve` could only start the product API in explicit `Loopback` mode with no TLS, so a second device on the same LAN could not reach the service over TLS — the open prerequisite of the MVP recovery scenario ("from a second device, authenticate over TLS to the headless service, reconnect to the same task and replay events").

## Decision

- Add two optional API-group flags `--api-tls-cert <FILE>` and `--api-tls-key <FILE>` to `synapbench serve`, all-or-none: only one of them, or an unreadable, missing, symlink, directory or other non-regular, empty, control-character-bearing or over-1024-byte PEM path (`symlink_metadata` + regular-file check + open), is refused before the database is opened as `invalid service input: api_tls`.
- Keep the accepted behaviour without the TLS pair: loopback-only plain HTTP (`BindMode::Loopback`, loopback `--api-addr` only, `tls: None`). With the TLS pair build `RemoteConfig { mode: BindMode::Lan, tls: Some(TlsConfig { cert_pem, key_pem }), allow_wildcard_with_tls: false, .. }`: `--api-addr` may be any unicast address (loopback included) and the wildcard addresses `0.0.0.0`, `::` and the IPv4-mapped IPv6 form `::ffff:0.0.0.0` stay refused up front as `invalid service input: api_addr`; the same refined check applies in WP02 `validate_config`. An unparseable certificate, a mismatched certificate/key pair or an expired certificate is refused at startup (`product API startup failed`) through the accepted WP02 startup path, without a ready line, tick, claim or task write (a missing or unreadable path is refused earlier as `api_tls`).
- Keep the ready line's three fixed keys (`contract_version` `14`, `kind`, `address`); `address` is the bound `host:port` and the scheme is `https` when the TLS flags are set.
- Reuse the accepted WP02 boundary unchanged: enrollment (`POST /api/v1/auth/enroll` with the one-time token), session cookies (`Secure` on TLS), `allowed_projects = [--project]`, allowed origins and the Origin/`X-CSRF-Token` check, `product_read_only` versus `--api-write`, revocation closing active streams (audited `session_revoked`/`stream_closed`, reason `session_inactive`), and the anonymous/revoked/plaintext refusals. No route, header, JSON field or TLS-termination alternative is added.
- Record the second-device setup procedure in `docs/runbooks/lan-tls.md` (certificate with the host name/IP as SAN generated outside the repository, trust step, exact `synapbench serve` invocation, one-time enrollment, session cookie handling, event-stream replay, revocation and stream closure, refusal checks, fixture-versus-live evidence boundary).

## Consequences

- A second LAN device can enroll once over TLS and read the live task list, task detail and event stream (and, with `--api-write`, the accepted write/control routes), while the default `synapbench serve` invocation keeps its loopback plain-HTTP boundary.
- The service stays fixture-backed process evidence: no live route credential, paid call, deployment or owner-executed second-device demonstration is part of this slice; the real MVP demonstration remains an owner-executed live-evidence gate.
- Residual risks recorded: the certificate files must be supplied and trusted out of band (no certificate-generation helper or trust-store loader) and must be regular files — symlinked certificate layouts (for example certbot `live/` links or container secret mounts) are refused as `api_tls` and must be copied into place; outside the write-enabled `POST /api/v1/admin/device-enrollments` issuance route there is no enrollment-token retrieval or reissue route, so a read-only instance needs a restart with a new one-time token file; the reverse-proxy and Unix-socket service modes remain unused by the CLI; a wildcard bind and a client-certificate mode stay unavailable by design.

## Alternatives rejected

- Starting `BindMode::Remote`/reverse-proxy mode or a Unix-socket service mode: not needed for the same-LAN second device and would add trusted-proxy/host-header configuration beyond the MVP.
- Allowing the wildcard bind with TLS (`allow_wildcard_with_tls = true`): expands the accepted WP02 default without a matching need; a LAN IP bind is explicit and auditable.
- Removing the loopback-only rule for plain HTTP or inferring TLS from the address: the accepted loopback plain-HTTP boundary stays explicit, and TLS is selected only by the flag pair.
- Adding a certificate-generation command or an enrollment-token reissue route: a separate feature with its own key-management and authority boundary; the runbook documents the external commands instead.

## Follow-ups

The owner-executed live second-device MVP demonstration over the real LAN, a certificate-generation helper or `synapbench`-owned enrollment-token issuance, enrollment-token retrieval/reissue, reverse-proxy and Unix-socket service modes, a required task goal and composer goal wiring/free-text submission (WP12), the pause route with a runner-supplied safe-point checkpoint, model/effort scope, the emergency-stop read/report route, approval persistence across restart, live browser evidence against a write-capable service, WP12 live binding completion, management views, WP10 analytics, the live second-device MVP demonstration, WP05/WP13/WP12 closure and Gates C/D remain open.
