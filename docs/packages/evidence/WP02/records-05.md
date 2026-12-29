# WP02 · Records 05

[Previous](records-04.md) · [Index](../../WP02-security-vault.md)

## Slice — TLS certificate rotation, trust installation and paired sessions (beta B4)

Status: accepted on 2026-12-29 under the standing owner approval (implementation `fe0eca0`, CI run [52552278761](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52552278761): commit-policy, checks, ui and desktop passed). Fixture evidence only; the second-device checks stay open.

### Gap analysis (master `89b84e6`)

| Item of the row | State before | Evidence | Gap |
|---|---|---|---|
| Rotate TLS certificates | Partial | `certificate generate` creates a fresh pair and refuses any existing path, symlinks included (`crates/impkeeper-security/src/certificate.rs:254-259`); `serve` reads the PEM files once at startup (`crates/impkeeper-security/src/remote.rs:809-825`) | No rotation procedure: the [runbook](../../../runbooks/lan-tls.md) only says to regenerate before expiry, which the command refuses on the same paths |
| Document trust installation | Partial | Runbook section 3 names `curl --cacert` and one line about a browser trust store | No fingerprint check on the second device, nothing on replacing a trusted certificate |
| Existing sessions after rotation | Missing (test) | Sessions live in the session store, not in TLS state (`crates/impkeeper-cli/src/serve.rs:927-933`) | No test restarts with another certificate |
| Revoked sessions after rotation | Missing (test) | Revocation survives a restart over plain loopback (`crates/impkeeper-cli/tests/service_product_api.rs:7504-7515`) | No test over TLS with another certificate |
| Durable pairing, Round 32 Q348 | Present, rotation untested | Restart and 30-day idle expiry (`crates/impkeeper-security/src/remote.rs:6282-6336`, `service_product_api.rs:7437-7538`) | Only the certificate change |
| Expired, mismatched or malformed pair | Present | `service_product_api.rs:4553-4663` and the following malformed test | None |
| Worker node pin after rotation | Present | The worker sends nothing to another certificate (`crates/impkeeper-cli/tests/worker.rs:371-403`); the runbook says to pair again | How to pair again (new state file, revoke the old entry) is not written down |

### Objective

A tested, documented rotation that keeps browser pairings and revocations, and a trust-installation text with the fingerprint check.

**Choice:** no `impkeeper certificate rotate` command. `certificate generate` into new paths, a stop, two renames and a restart cover it; a command would have to invent backup, overwrite and restart policy. No production code changes.

### Non-goals

CA-issued or ACME certificates, live reload, trust-store automation, a TLS UI, changes to pairing or session policy, live second-device checks and closing Gate B.

### Contracts

[Security](../../../contracts/security-contracts.md) (certificate rotation rule). No version constant, command, route, key or label changes.

### Allowed files

`crates/impkeeper-cli/tests/service_product_api.rs`, `docs/runbooks/lan-tls.md`, the security contract, this record, the [WP02 brief](../../WP02-security-vault.md), the [B4 row](../../../work-plan/beta-dispatch.md), the [beta index](../../../work-plan/beta-release-ready.md) and the [MVP task list](../../../mvp-task-list.md).

### Acceptance checks

- A real-process loopback TLS test runs the runbook's own shell blocks: the running service keeps the old certificate until restart; afterwards it serves the new fingerprint, a client trusting only the old certificate fails the handshake, the paired session reads and writes without a new token, the revoked session and the used token are refused.
- The runbook's fingerprint command prints the value `certificate generate` reported.
- Existing certificate, TLS and pairing tests stay green.

### Budget

One implementation session (cap 4 agent-hours); fixtures only, no live provider calls, no paid services.

### Result and limits

- Documented rotation procedure in [the LAN TLS runbook](../../../runbooks/lan-tls.md#rotate-the-certificate): `certificate generate` into `.next.pem` paths, a fingerprint check on each device, two same-directory renames, a stop and restart, trust re-installation, removal of the old certificate and the worker re-pairing steps; the [security contract](../../../contracts/security-contracts.md) records the rotation rule. No production code change.
- The new test `cli_serve_runbook_certificate_rotation_keeps_paired_and_revoked_sessions` (`crates/impkeeper-cli/tests/service_product_api.rs`) runs the runbook's own five rotation blocks against a real loopback `serve`: the old certificate is served until the restart, the new fingerprint is served after, the device check prints the value `generate` reported, the paired session reads and writes after rotation and restart without re-authentication, and the revoked session and the used tokens answer `401`.

The rotation test runs the runbook's shell blocks over real processes and loopback TLS. It does not prove more than that:

- The LAN subject alternative names are replaced by `localhost`.
- The client is a test TLS client; no browser reload was run.
- `serve` runs with the test's own arguments, not the section 4 command.
- Worker re-pairing after a rotation was not run end to end.
- Trust-store acceptance of a `CA:FALSE` certificate and removal of the old one are unverified.

Open owner-run checks: the installation on a real second device and a rotation with that device (browser reload and worker re-pairing included).

### Review and gates

- Independent review: `VERDICT: approve` with two important and two minor findings, all fixed in `fe0eca0`: the runbook step 2 named no device file while the test copied it under the old name (now `~/.config/impkeeper/lan-cert.next.pem` with its own bash block, a `mv` after the restart and five rotate blocks expected by the test); the limits were missing here and in the MVP task list while the runbook stated browser and worker outcomes as fact; the phone certificate-viewer wording; the security-contract anchor link. No focused re-review was needed (documentation and test fixes only, owner verification-depth preference).
- Local gates: `service_product_api` rotation test 1 passed (46 filtered out); `certificate` 3 passed, `worker` 2 passed; clippy for `impkeeper-cli --all-targets` with `-D warnings`, `docs_links` (1 passed), `cargo fmt --all --check`, `git diff --check` and `scripts/pre-push.sh --base origin/master` all clean. No contract version bump and no ADR.
