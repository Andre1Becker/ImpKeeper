# Scope and budget

[WP02-security-vault](../WP02-security-vault.md)

## Objective and non-goals

Implement the WP02 security primitives that gate B needs and that later packages enforce: the runtime policy and approval model, the encrypted built-in vault and secret broker with scoped/expiring/revocable grants, the authenticated remote boundary (TLS, sessions, CSRF, trusted proxy, socket permissions, separate interactive grants), fail-closed Linux worker sandbox profiles with capability-removal refusal, redaction/scanner primitives and the tamper-evident secret-free audit log. Execute the WP02-owned negative tests from the [threat model](../../discovery/1c-threat-model.md) against synthetic fixtures F1–F7.

All work is local fixture/tool evidence. No live provider/account, credential, paid call, remote deployment, real second device, telemetry or schedule is authorized by this package.

Non-goals: provider adapters or live calls (WP03), agent loop and real tool implementations (WP04), persistent task queue/recovery/emergency-stop orchestration (WP05), quota/budget routing (WP06), context/retrieval engines (WP08), extension manager (WP09), product UI shell and rendered-stream UX (WP12), SSE transport/client UX and export UI (WP13), release packaging and independent review sign-off (WP15). Controls that WP02 provides as primitives are tested here at the runtime/broker boundary; model-driven end-to-end injection, MCP/browser tool flows and UI rendering remain owned by later packages.

## Scope

Allowed files and directories (create only where the package delivers real, tested content):

- `crates/` — new `impkeeper-security` crate (policy, approvals, vault crypto, broker, grants, audit chain, redaction/scanner), an `impkeeper-remote` crate or module set for the authenticated remote boundary, sandbox launcher/library and worker probe used by tests, plus the minimal changes to `impkeeper-core`, `impkeeper-storage`, `impkeeper-cli` and `impkeeper-fixture` needed to integrate the reviewed contracts and expose reproducible CLI checks
- `migrations/0002_security.sql` (and only forward migrations actually needed), versioned format/contract documents in `docs/contracts/security-contracts.md` with any change recorded as a version bump or ADR
- `fixtures/` — synthetic F1–F7 fixture data, generated test certificates (never real keys), canary values; no real credentials
- `docs/adr/` for new trade-offs, this package brief for results, minimal status updates in existing docs (`docs/roadmap.md`, `docs/work-plan.md`, `docs/packages/README.md`, `docs/contracts/foundation-contracts.md` version note if a foundation contract changes)
- `scripts/`, `.github/workflows/ci.yml`, `deny.toml`, `.gitleaks.toml` where a real reproducible WP02 gate is added (scanner/canary check, sandbox probe, crypto vectors), extending — never weakening — the WP01 gates
- Do not modify or delete completed WP00 discovery records, `spikes/` fixtures or the WP01 result record, except to reference them.

Allowed tools: local Rust toolchain (`cargo`, `rustc`, `rustfmt`, `clippy`), local SQLite tooling, local `cargo-deny`, local secret scanner, local Git/file tools, pinned package-registry dependencies needed to build tested components, Linux fixtures available on the host (unprivileged namespaces, Landlock, seccomp, cgroups/loopback sockets as available), generated test certificates and local loopback/Unix sockets. No live provider calls, real accounts, credentials, paid services, remote deployment, telemetry or schedules. Default CI and tests remain live-call-free.

Public contracts to agree before parallel work (to be recorded in `docs/contracts/security-contracts.md`, version 1, when execution starts):

- Policy model: risk tiers R0–R4, profiles (Observer/Assistant/Developer/Operator/Autonomous/Custom as policy presets that never bypass isolation/security/budget), fixed precedence security policy > project/global rules > user/task instructions, decision object (allow/ask/deny) with reason, and confirmation that model/classifier text never creates authority (ADR 0003, Round 4 Q38/Q44/Q45/Q52).
- Approvals: immutable request hash binding project, task, tool, operation, target, parameters, credential scope and risk; invalidation on material change or expiry; reading ≠ consent; unanswered/ambiguous = deny; R3/R4 high-assurance reauth; stored grant/approval visibility and revocation (Q44, UI-07).
- Vault: versioned encrypted format (candidate XChaCha20-Poly1305 + Argon2id with OS randomness), random master key separated from its protection, unlock modes (manual/desktop-session/timed/unattended/strict), named-scope unattended grants, rotation, locking, encrypted backup/restore with independent recovery protection, memory-clearing expectations and locked-vault behavior (`waitingForCredential`, no retry loop, no env/plaintext fallback) (Q39–Q41, VLT-01/05/07).
- Secret broker and grants: credential references reveal no value and confer no rights; scope binds project, agent, tool, target, operation, task, time, approval and workflow; explicit sharing configuration; one-time grants consumed atomically; target/redirect validation and domain allowlist; per-call worker injection with sanitized results and secret-free audit (Q42/Q43, PRJ-04, TOL-07, VLT-02/04/06).
- Audit: append-only, secret-free, hash-chained/sequenced audit entries written via a trusted runtime path, covering auth, grants, approvals, credential use, targets, blocked actions, sandbox violations, browser/remote sessions and policy changes; verification and safe export; retention (Q53, DAT-04).
- Remote boundary: explicit setup mode selection (local Unix socket / loopback / LAN / private network / HTTPS reverse proxy), default loopback/socket-only, owner-only socket permissions and peer-credential checks, owner enrollment without default password, per-device sessions with expiry/revocation closing active streams, CSRF/Origin/Host validation, no tokens in URL/logs, startup refusal for missing/invalid/expired TLS, trusted proxy/forwarded-header allowlist, separate scoped authorization for remote interactive terminal/browser control, critical-action reauth (Q50, UI-01–04, UI-08/09, SVC-01/03/04).
- Sandbox: separate worker profiles (read, edit, build/test, browser, plugin, infrastructure, MCP), Linux OS mechanisms without a required container daemon, per-profile filesystem/network/credential restrictions, and explicit capability-removal refusal with visible reason (ADR 0010, Q46, TOL-01/04, VLT-03).
- Redaction/scanner: centralized redaction boundary for prompts/events/artifacts/checkpoints/logs/exports/telemetry/audit with allowlisted event payload fields, fail-closed scanner gate and property/fuzz generators for nested/encoded secret-like strings (F7, DAT-01, SVC-04, PRV-05).

## Budget

Proposed 2026-12-16, accepted by the owner 2026-12-16 before execution:

- Time: cap of about 10 agent-hours for the package (implementation, fixtures/tests, gates, documentation). If the cap is approached, report remaining acceptance tests as open rather than claiming package completion.
- Cost: €0; no paid calls, no live provider accounts, no real credentials, no remote deployment.
- Environment: local repository, build/test tooling and Linux sandbox fixtures only; package-registry downloads for pinned dependencies only; generated test certificates, loopback/Unix sockets and fake clocks only.
- Actual time, token and cost use recorded per package in the Result section; token usage is not exposed by this runtime and is not estimated.
- Post-closure slice (operator vault and provider-consent seeding commands): budgeted separately from the closed package cap at a maximum of four agent-hours, €0 external spend, local fixtures, generated test certificates and disposable files only (see the slice section below).
