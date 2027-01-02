# WP02 — Policy, vault, broker and remote boundary

- Status: Complete. Open remainder: Independent security review (Gate E); data classes and disclosure profiles (Q278, with WP03; [beta B1](evidence/WP02/records-03.md) accepted with fixture evidence; live provider terms open); emergency-stop live evidence. Status history and per-slice evidence are in the [slice evidence](evidence/WP02/evidence-04.md#status-history).
- Cross-package slice: [effective autonomy and persistent overrides](evidence/WP01/records-05.md#slice-14--effective-projectprofile-autonomy-and-persistent-overrides-beta-s4) (beta S4) is recorded in the WP01 brief.
- Cross-package slice: [task-bound shell dispatch applies the effective project/profile autonomy](evidence/WP01/records-11.md) (beta S4 continued) is recorded in the WP01 brief.
- Dependencies: WP00 (complete, accepted 2026-12-16); WP01 (complete, accepted 2026-12-16; implementation relies on the reviewed [foundation contracts](../contracts/foundation-contracts.md))
- Reviewer: owner (Andre1Becker) for gate B; independent review required for vault cryptography, sandbox enforcement and the remote boundary before any control is claimed as release-ready (Round 4 Q40/Q46, ADR 0010, WP15)

## Package files

- [Objective, scope and budget](details/WP02-scope.md)
- [Acceptance tests](details/WP02-checks.md)
- [scoped provider-key redaction; exact-key scan of retained run files; Slice history](evidence/WP02/records-01.md)
- [Result](evidence/WP02/records-02.md)
- [Data classes and provider disclosure profiles (beta B1)](evidence/WP02/records-03.md)
- [Emergency stop bound to the grant store in use (beta B2)](evidence/WP02/records-04.md)
- [Certificate rotation and paired sessions (beta B4)](evidence/WP02/records-05.md)
- [B5 phone lab browser origin (Q2a)](evidence/WP02/evidence-06.md)
- [Cross-link — U3 live vault lock/unlock over the WP02 broker vault (beta U3 partial accepted; WP13 lead, reuses the accepted vault and broker lock state)](evidence/WP13/records-06.md)
- [Cross-link — U3 continued interactive grants read route and live panel over the accepted WP02 interactive grant boundary (beta U3 partial; WP13 lead; grant issuance UI open)](evidence/WP13/records-11.md)
- [Cross-link — FT-04b offline Cargo build/test in the sandbox: read+execute-only host cargo-home dependency cache and kept seccomp socket denial (accepted partial with fixture/loopback evidence; WP04 lead; implementation `5f535bc3`, CI run 53310299047; shell contract 5, runner contract 44)](evidence/WP04/records-13.md)
- [Evidence by topic](evidence/WP02-security-vault-slices.md)
