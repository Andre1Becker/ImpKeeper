# SynapBench security contracts (WP02)

**Status:** version 1 contracts for the security package, created 2026-12-16. They extend the [foundation contracts](foundation-contracts.md) for WP03+ integration. Changes require a recorded version bump or an ADR.

## Contract and format versions

| Contract | Constant | Current | Notes |
|---|---|---|---|
| SQLite schema | `DB_SCHEMA_VERSION` | 3 | Version 3 was added by WP03 `0003_provider_catalog.sql` (provider catalog/consent/route/constraint tables); `0002_security.sql` adds the append-only `audit_log` table and triggers. Forward-only; downgrade requires a backup restore. |
| Vault file format | `VAULT_FORMAT_VERSION` | 1 | JSON envelope with `SYNAPBENCH-VAULT` magic; unknown versions are rejected before decryption. |
| Vault backup format | `BACKUP_FORMAT_VERSION` | 1 | Encrypted envelope with `SYNAPBENCH-VAULT-BACKUP` magic, checksum and independent recovery KDF. |
| Audit schema | `AUDIT_SCHEMA_VERSION` | 1 | Hash-chain material and entry `schema_version`. |
| REST/JSON API | `API_SCHEMA_VERSION` | 1 | `/api/v1/...` routes in the remote boundary contract. |

Event, replay-cursor, API and DB versions remain independently versioned per the foundation contract.

## Policy and approval contract

- Fixed precedence: cross-project denial, missing required isolation, exhausted budget, project-policy denial, then profile preset, then default deny. `untrusted_context`/model text is never read for a decision.
- Profiles: `Observer` (read-only), `Assistant` (ask for R2+), `Developer`, `Operator`, `Autonomous` (R3 requires narrow project pre-authorisation else ask; R4 always high-assurance approval), `Custom` (R0 only unless extended). No profile bypasses isolation, security or budget.
- Risk tiers: R0 observe, R1 low (sandboxed), R2 modify, R3 sensitive, R4 critical. R3/R4 owner decisions require a fresh reauthentication proof within 120 seconds.
- Approval binding: `ApprovalScope` hashes project, task, tool, operation, target, parameters, credential scope and risk with SHA-256. A material change invalidates the approval; one-time approvals are consumed atomically; opening the inbox creates no grant; timeout/ambiguous resolution leaves the action blocked. `OwnerPrincipal` cannot be constructed from model/tool input.

## Vault and broker contract

- Crypto: XChaCha20-Poly1305 with random 96-bit XNonce per message, Argon2id key derivation (production defaults 19 MiB, 2 passes, 1 lane; fixture parameters 64 KiB, 1 pass, 1 lane), fresh random salt per KDF change, OS randomness for keys/nonces. A random master key is wrapped by the passphrase-derived key and never stored in plaintext. Authenticated additional data binds magic, format version, KDF parameters, credential project, id, kind and version. See [ADR 0014](../adr/0014-wp02-vault-and-audit.md).
- Unlock modes: `manual`, `desktop_session` (provider-issued key boundary), `timed` (expires by injected clock), `unattended` (named `(project, credential)` scope only; full scope refused) and `strict` (explicit unlock after open/restart; no auto-unlock). Locking zeroizes the session key. A locked or expired vault returns `WaitingForCredential` without retry loops and never falls back to process environment/plaintext credentials.
- Backup/restore: `Vault::backup` always encrypts under an independent recovery passphrase (Argon2id + XChaCha20-Poly1305 plus SHA-256 ciphertext checksum). Empty recovery passphrases are refused; there is no plaintext backup API. Restore rejects wrong keys, tampered ciphertext, checksum mismatch and unsupported/downgraded versions without partial secret output.
- Grant scope: `Grant` binds credential reference, project, agent, tool, operation, `TargetRule`, optional task/workflow, expiry, one-time flag, optional approval id and revoked/consumed flags. `TargetRule` has exact allowed hosts (no wildcards/unspecified hosts), ports, optional path prefix and allowed resolved IPs.
- Broker order of checks: project-owned credential reference (foreign and unknown refs return the same `CredentialUnavailable`; no unlock/injection), redirect validation (cross-host/cross-port/malformed redirects denied), matching grant + expiry/revocation/consumption, approval revalidation, vault lock check (visible `WaitingForCredential`, one-time grant not burned), atomic one-time consumption, decryption, worker injection through a closure only, redaction of output and fail-closed refusal if the secret survives. Audit records metadata only.
- Credential rotation bumps the credential version and clears cached use; automated TOTP requires a matching workflow grant and is denied without it.

## Audit contract

- `audit_log` rows: `seq`, optional `project_id`, `actor`, `action`, `target`, `outcome`, `detail_json`, `created_at`, `prev_hash`, `hash`, `schema_version`. `hash = SHA-256(canonical JSON of prev_hash, project, actor, action, target, outcome, detail_json, created_at, schema_version)` with a 64-zero genesis hash.
- Only an `append` API exists. SQLite triggers reject `UPDATE`/`DELETE`; local-admin tampering that drops triggers is detected by chain verification (`ChainBroken(seq)`). Export refuses a broken chain.
- Entries fail closed if detail keys look secret-bearing (`secret`, `password`, `passphrase`, `token`, `cookie`, `authorization`, `api_key`, `credential_value`) or if a registered secret value appears in any field. Blocked actions, auth failures, grants, approvals, credential use/denial, sandbox violations, browser/remote sessions and policy changes are recorded secret-free; the log survives reopen/restart.

## Remote boundary contract

- Modes: explicit `LocalSocket`, `Loopback`, `Lan`, `PrivateNetwork` or `ReverseProxy`. No mode selected refuses startup. LAN/private modes require a valid non-expired TLS config (parsed and checked against the injected clock) and refuse unspecified/wildcard binds unless explicitly configured with TLS (`allow_wildcard_with_tls`). Reverse proxy mode requires trusted proxies, allowed hosts and a loopback bind.
- Local socket is created with mode `0600`; unauthenticated `/health` is the only data-free endpoint. All `/api/v1/...` routes require a valid per-device session cookie before routing/stream subscription.
- Enrollment uses a one-time token in `X-Enrollment-Token`; re-enrollment requires the owner session plus fresh reauth. Tokens in URLs are rejected. Cookies are `HttpOnly; SameSite=Strict` and gain `Secure` in TLS or reverse-proxy modes.
- Sessions carry device id, role, expiry, CSRF token and `allowed_projects`; a newly enrolled session receives the server-configured `RemoteConfig::allowed_projects` list (fixtures set it explicitly; an empty list grants no project and every project route or stream returns `403 {"error":"project not allowed"}`), and enrollment is audited under the first configured allowed project. `RemoteConfig::product_read_only` restricts a server instance to `GET /health`, one-time enrollment and the three read-only product API `GET` routes; every other authenticated request returns `403 {"error":"route_not_allowed"}` and is audited as a blocked action with reason `route_not_allowed`. Revocation and fake-clock expiry take effect per request and close active SSE streams. CSRF (`X-CSRF-Token`) and an allowlisted `Origin` are required on state-changing requests and stream subscriptions; a same-origin browser GET stream subscription carries no `Origin` and is accepted only on a GET stream request (path ending `/events`) with the `Sec-Fetch-Site: same-origin` fetch-metadata signal and the session `X-CSRF-Token` (ADR 0106); state-changing requests never use that signal and keep requiring an allowlisted `Origin`, a present `Origin` must still be allowlisted, and a missing, `none`, `same-site` or cross-site signal is refused (`403 csrf or origin check failed`). Critical actions (session revocation, device enrollment issuance, interactive grant management) require fresh reauth within 120 seconds.
- Reverse proxy: `X-Forwarded-Proto`/`X-Forwarded-For` are honoured only when the peer is in `trusted_proxies` and `Host` is in `allowed_hosts`; untrusted/spoofed headers never grant access or secure status. Plaintext clients on a TLS port receive no HTTP response.
- Interactive terminal/browser control requires a separate scoped grant (session, project, `terminal`|`browser` scope) issued by the owner with fresh reauth; narrowing and mid-session revocation deny further starts. Control/approval API bodies reject unknown/forged fields, illegal actions, negative/oversized values and malformed JSON with 4xx and audit blocked requests; server-derived project scope denies another project's task.
- SSE publishing redacts payloads before storage/broadcast; subscribers receive only their project/task events and only metadata-free secrets.

## Sandbox contract

- Profiles: `read`, `edit`, `build-test`, `browser`, `plugin`, `infrastructure`, `mcp`. `read`/`browser` are read-only inside the project; edit-capable profiles write only inside the project.
- Enforcement: Linux Landlock (ABI v1 filesystem rights, ruleset allowed only beneath the canonical project root) followed by a seccomp BPF deny-list (ptrace, mount/umount, module load/delete, kexec, keyring, setuid/setgid/capset class, sockets/connect/bind/listen/accept, chroot/pivot_root, bpf, process_vm read/write, mount_setattr) with `no_new_privs`; architecture check kills on non-x86_64.
- Fail-closed: missing Landlock or seccomp or failed application makes the worker print a visible reason and exit 2 before running any probe/tool. `SYNAPBENCH_TEST_DISABLE_CAPABILITY=landlock|seccomp` simulates missing kernel capability for the refusal test only. The launcher clears the environment except `PATH`.
- Worker probes record denial of outside read/write, vault-path access, socket connect, ptrace, mount, module load, network socket, setuid, plus absence of env secrets and continued project read access. The native test runs on Linux; if the host cannot provide both capabilities the test fails closed.

## Redaction and scanner contract

- `Redactor` registers raw secrets plus base64 (padded/unpadded, URL-safe), hex (lower/upper) and percent-encoded variants for secrets of at least 6 bytes. Redaction runs before persistence/stream/export and aborts writes on error.
- `SecretScanner` scans directories and bytes for raw/encoded values and reports paths only. `guarded_export` fails if the redactor errors or if any registered secret survives in output. `build_diagnostic_bundle` applies the same gate to auth header/prompt/tool output/environment/trace parts; a redacting panic hook sanitizes forced panic output.

## CI and CLI checks

New reproducible commands (extending the WP01 CI gates):

- `synapbench audit-verify --db <path>` — verifies the audit hash chain and prints entry count/head hash; fails on tamper.
- `synapbench security-fixture --dir <dir> --audit-db <db>` — runs the deterministic F1/F2 policy/path/vault/broker/audit/scanner fixture and prints `{ok, checks, audit_entries, canary_findings}`.
- `synapbench scan-canaries --dir <dir> --canary <value>` — fails closed (non-zero) when a canary is found; findings contain paths only.
- `synapbench-sandbox-worker --profile <p> --project-root <dir> --outside-file <f> --outside-write <f>` — native Landlock+seccomp probe; exit 2 on missing capability, exit 3 on any probe failure.

## Layout additions

- `crates/synapbench-security`: policy, approvals, vault, broker, audit, paths, browser fixture, scanner, remote boundary, sandbox library and `sandbox_worker` binary.
- `migrations/0002_security.sql`: `audit_log` schema and append-only triggers.
- Blueprint/limits to note for integrators: remote HTTP is a minimal HTTP/1.1 fixture server (one request per connection plus SSE), not the final product server; POST body limits are 64 KiB; the vault unlock provider is a trait boundary awaiting Secret Service/TPM integration; native sandbox tests require Linux Landlock+seccomp. Independent cryptography, sandbox and remote-boundary review remains a WP15 gate.
- The [product API contracts](product-api-contracts.md) version 5 (WP13) extend this boundary with durable read-only routes (version 1, WP13 first slice), the version 2 write routes (task submission and stop, cancel and resume controls with owner role and fresh reauthentication, audited as metadata only), the version 3 steering and instance-level emergency-stop/release routes (owner role and fresh reauthentication before body parsing, metadata-only audit with the fixed action and at most the selected count, seven-key state-only emergency-stop responses without halted snapshots or uncertain effects, and a release selection limited to the session's allowed projects) and the version 5 optional task-submission goal binding (a goal of 1..=512 non-control characters creates the task and a retained initial step-0 checkpoint in one immediate transaction, a goal the configured redactor would change fails closed with `invalid_body` before any write, and the goal text stays out of responses, event payloads and audit metadata): bounded task listing, task detail and the stored-event SSE stream with signed replay cursors, explicit resync and fail-closed redaction over the existing storage replay API. `API_SCHEMA_VERSION = 1` and schema 32 stay unchanged; the WP05 service slice (ADR 0093) configures the session project scope through `RemoteConfig::allowed_projects` and the read-only surface through `RemoteConfig::product_read_only`, and optionally serves these routes from `synapbench serve` on an explicit plain-HTTP loopback boundary; version 4 adds the approval inbox and decision routes over the accepted in-memory WP02 `ApprovalStore` (fixed sixteen-key summary, owner role and fresh reauthentication before body parsing, scope-hash-bound decisions, metadata-only audit and fail-closed redaction). Since runner contract version 12 the service can optionally expose the write/control surface behind the opt-in `synapbench serve --api-write` flag (`product_read_only = false` with a third SQLite connection for `StorageProductControl`; approval routes stay `503 source_unavailable`; the whole non-read-only WP02 remote boundary, including device-enrollment issuance with its fixture-strength deterministic token derivation, becomes reachable under the same owner-role and fresh-reauthentication gates; an active emergency stop and a goal-less candidate are non-fatal `busy` ticks that keep the loop polling; a goal-bearing submission is executed by the unchanged runner), while the default exposure stays read-only (ADR 0108). Only the pause and model/effort scope routes, the emergency-stop read/report route, a required task goal and composer goal wiring, a shared/durable approval source for the service, UI binding, analytics and generated contract types remain carried forward.
