# ADR 0131 — WP05 certificate-generation command (`certificate generate`)

- Status: accepted 2026-12-23 under the standing owner approval; fixture-backed ([implementation CI 51433672803](https://github.com/Andre1Becker/SynapBench/actions/runs/51433672803) on `f3b824efefab693a9dc276bdbef22c57f0653dc9`; acceptance-commit CI [51435831692](https://github.com/Andre1Becker/SynapBench/actions/runs/51435831692) on `2cfeb05d03bd499bdcd3c88312e252ce619ad7a4` passed). [WP05 evidence](../packages/evidence/WP05-orchestrator-slices.md#accepted-slice--certificate-generation-command-and-durable-service-enrollment-token-store) records scope and open items.
- Decision scope: the `synapbench certificate` command group (`crates/synapbench-cli/src/certificate.rs`, `crates/synapbench-cli/src/main.rs`), the shared certificate validation/generation module (`crates/synapbench-security/src/certificate.rs`, exported from `lib.rs`), [runner contract](../contracts/runner-contracts.md) version 20 (`RUNNER_CONTRACT_VERSION = 20`, `crates/synapbench-orchestrator/src/runner.rs`), the real-process CLI tests (`crates/synapbench-cli/tests/certificate.rs`) and the runbook `docs/runbooks/lan-tls.md`; product API contract 12, schema 34, orchestrator contract 37 and UI contract 29 unchanged beyond the product API version bump shared with ADR 0132

## Context

The accepted LAN TLS service mode (`synapbench serve --api-tls-cert`/`--api-tls-key`, ADR 0111) requires a certificate/key PEM pair as regular non-symlink files with a valid non-expired certificate and matching key. The second-device runbook `docs/runbooks/lan-tls.md` had the operator generate a self-signed certificate with `openssl req -x509` and set the private-key mode by hand, while the WP05 enrollment-token slice (ADR 0130) introduced a `synapbench`-owned helper for the token file and left the certificate helper as an open follow-up in the [MVP task list](../mvp-task-list.md) item 2. Certificate generation is a local, self-signed LAN helper only: no ACME, CA or trust-store integration exists or is authorized by this decision.

## Decision

- Add the `synapbench certificate generate` command with required `--cert-file <PATH>` and `--key-file <PATH>`, a repeatable required `--san <VALUE>` (1..=16 entries), `--days <N>` default 30 (1..=365) and `--common-name <NAME>` default `synapbench-lan` (1..=64 visible non-whitespace ASCII characters, 0x21..=0x7e); missing or unknown arguments exit with code 2 and invalid input is refused with fixed labels `invalid certificate input: certificate_file`, `invalid certificate input: certificate_san`, `invalid certificate input: certificate_days` and `invalid certificate input: certificate_common_name`.
- Accept bare IPv4/IPv6 addresses and DNS names as SAN entries (DNS labels 1..=63 bytes, total at most 253 bytes, ASCII alphanumeric or hyphen, no leading/trailing hyphen, no wildcard, no duplicates case-insensitively for DNS or by parsed address for IP, no whitespace or control characters); preserve SAN order in the certificate and in the JSON output.
- Generate a self-signed ECDSA P-256 key pair (`rcgen`, already a security and CLI dependency; `KeyPair::generate_for(PKCS_ECDSA_P256_SHA256)`), with the configured common name, `IsCa::ExplicitNoCa` (CA:FALSE), key usage digitalSignature and extended key usage serverAuth, valid from the current UTC date 00:00 to `days` later 00:00 UTC, so the resulting PEM pair is accepted unchanged by `serve --api-tls-cert`/`--api-tls-key`.
- File rules: both path texts must be valid UTF-8, non-empty, at most 1024 bytes and control-free, and the cert/key paths must differ; both parents must be existing directories and both target paths must not exist (file, symlink or directory); create the certificate with `create_new` and mode 0644 and the private key with `create_new` and mode 0600, write and `sync_all`, sync the parent directory (both parents when different), remove both created files on any write failure (`certificate write failed`), and report key/certificate generation failure as `certificate generation failed`. No private key material or key PEM is ever printed.
- Print one JSON line with exactly `cert_file`, `key_file`, `generated` (`true`), `san`, `not_before`, `not_after` (unix seconds) and `sha256_fingerprint` (lowercase hex SHA-256 of the certificate DER).
- Update `docs/runbooks/lan-tls.md` to replace the external `openssl` step with the command and record the fingerprint/validity fields; no serve flag, route, schema or service behavior changes.

## Consequences

- Operators can generate the LAN TLS pair with one validated, non-overwriting command whose output carries the validity window and SHA-256 fingerprint for the second-device evidence record, and the generated pair is consumed by the accepted TLS startup validation.
- The runner contract version becomes 20 because the `synapbench` CLI surface grows.
- Residual risks recorded: fixture-backed local process evidence only (no live second-device demonstration, no trust-store installation); the validity window starts at the current UTC date 00:00 and is capped at 365 days, so renewal is still manual; the certificate is self-signed and must be copied and trusted out of band; consumers that reject a self-signed leaf as trust anchor or require an explicit CA/chain may still need an external CA.

## Alternatives rejected

- Shelling out to `openssl` from the CLI: adds an unbounded external tool dependency and a second set of file/permission rules; `rcgen` is already vetted and used by fixtures.
- Generating a long-lived certificate by default or supporting arbitrary SAN syntax/wildcards: expands the trust surface without a need; bounded days, explicit IP/DNS SANs and no wildcard keep the helper reviewable.
- Overwriting existing certificate/key files or following symlinks: could overwrite an unrelated file or redirect the private key; `create_new`, mode 0600 and refusal of existing paths (including symlinks) fail closed.

## Follow-ups

The owner-executed live second-device MVP demonstration over the real LAN, certificate renewal/rotation and trust-store installation, the remaining WP12 live UI binding, WP12/WP13 live browser and second-device evidence, WP10 analytics, the reproducible demo fixture/runbook, WP05/WP13/WP12 closure and Gates C/D remain open.
