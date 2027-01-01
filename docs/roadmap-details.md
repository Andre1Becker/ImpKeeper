# Roadmap details

[Current priorities and gates](roadmap.md)

## Phases

| Phase | Packages | Exit |
|---|---|---|
| Discovery | WP00 | Sourced provider/license matrix, threat model, ADRs, storage/recovery/isolation/provider/UI prototypes; stack confirmed. Blocks WP01. |
| Foundation | WP01, WP10 event schema, WP12 mockups | Build, migration and replay reproducible in CI. Three UI concepts presented for owner choice. |
| Security and runtime | WP02, WP03, WP04 | Policy engine, vault, remote auth, isolated tools; provider adapters; agent loop and MCP. |
| Orchestration | WP05, WP06, WP07 | Persistent tasks, recovery, failover, context engine and rotation. Shared handover contract agreed before parallel WP07 work. |
| MVP demonstration | WP02–WP10, WP12, WP13 slices | Two authorized generative routes; remote second-device recovery scenario in the work plan passes with real evidence. |
| Chat surface | WP18 | Persistent project conversations in the live UI with tools and approvals (Round 33); see [scope and remaining checks](packages/WP18-conversations.md). |
| Product completion | WP08–WP11, WP13, WP16, WP17 | Isolated knowledge, extensions, full telemetry, adaptive routing, complete interface, Android mobile companion, activity office and app-wide achievements. |
| Optimization | WP14 | Proposals, regression tests, rollback; Suggest default, no automatic structural changes. |
| Release | WP15 | Packaging, upgrade/restore, security and architecture review, documentation. |
| Later (post-1.0) | Round 22 P2 items: speculative execution opt-in (Q274), distributed workers with own ADR (Q273), hardware awareness beyond CPU/RAM admission, local model benchmarking, offline mode, portable project bundles, natural-language configuration | No 1.0 gate; enter only after release |

## Decided, not implemented

| Decision | Content | Owning packages |
|---|---|---|
| [Round 22](round-22-decisions.md) | Data classes and disclosure profiles (Q278), reversible operations (Q275), `experience` records (Q281), registry, estimation and calibration (Q271/Q282), disaster recovery (Q280) | WP02/03, WP05, WP08, WP10/11/14, WP15 |
| [Round 23](round-23-decisions.md) | Remaining installation doctor checks | WP01 and owning packages |
| [Round 24](round-24-decisions.md) | Advisory per-task model and effort recommendation | WP11 ranking; WP12/13 display |
| [Round 25](round-25-decisions.md) | First-run wizard, `impkeeper setup`, project and profile wizards | WP01 and owning packages |
| [Round 26](round-26-decisions.md) | Compression-compatibility detection | WP07; WP10/13 display |
| [Round 28](round-28-decisions.md) | Interface levels, contextual surfacing, habit adaptation (study and visual round first) | WP12 |
| [Round 31](round-31-decisions.md) | Pairing phones (QR) and worker nodes (8-character code); identity only, no remote execution; [QR pairing slice](packages/evidence/WP02/evidence-04.md#accepted-slice--pair-a-phone-by-qr-code) accepted (fixture evidence; [phone check](packages/evidence/WP13/evidence-01.md#owner-check--phone-pairing-by-qr-code-2026-12-27) passed); [worker pairing slice](packages/evidence/WP02/evidence-01.md#accepted-slice--pair-a-worker-node-by-code-identity-only) accepted (fixture evidence, two-machine check open); [web device management slice](packages/evidence/WP13/evidence-17.md#accepted-slice--pair-a-phone-from-the-web-ui-device-list-and-revocation) accepted (loopback evidence; phone pairing checked, phone revocation not exercised) | WP02; WP05, WP12/13, WP16 |
| [Round 32](round-32-decisions.md) | Owner's manual test: no re-authentication anywhere, durable device pairing, emergency-stop wording (implemented, [ADR 0172](adr/0172-remove-reauth-durable-device-sessions.md)) | WP02, WP12/13 |
| [Round 33](round-33-decisions.md) | Chat as the central surface; lean project and agent profile creation first, then chat, then the first-run wizard | WP12, WP13 and owning packages |

## Highest risks

- Provider authentication, subscription terms and quota behavior are unverified and vary by account; discovery must cite sources and separate experimental routes.
- Cryptography, sandboxing and remote access need independent review before stable.
- Task recovery across uncertain external effects cannot promise exactly-once behavior; reconciliation and owner decisions are required.
- Context optimization savings and routing gains are hypotheses until measured against baselines; no savings are claimed yet.
- Compatibility with Hermes, Claude Code, Codex and other ecosystems is a target, not tested support.
