# Scope and budget

[WP15-integration-release](../WP15-integration-release.md)

## Objective and non-goals

Run coding, smart home, SSH and browser end-to-end scenarios, security review, load and recovery tests; deliver a Linux package, systemd service, backup, optional Hermes import, English README and operations guide (project brief). Demonstrate fresh installation, upgrade, restore, remote access, quota failover, rotation and isolated project work; build packages, sign artifacts, generate SBOM and verify checksums; prove upgrade from the previous release with backup and restore and a refused downgrade without restore (Q185); ship the documentation set from Q186 (quickstart, installation, remote access, vault recovery, backup/restore, operations runbook, user guide, extension author guide, architecture and ADRs, Hermes migration guide, troubleshooting, security policy, third-party notices). Implement consistent encrypted whole backup (database, artifacts, project configuration), restore into an empty installation, defined degraded modes (provider unavailable → wait/failover, vault locked → wait for credentials, storage error → read-only and no new tasks, UI down → service continues) and no backup schedule unless the owner enables it (Round 22 Q280); exercise the offline-mode release scenario and portable project bundle export/import without secrets or active leases (Q284); support guided, non-destructive Hermes migration (Q135).

Non-goals: no new feature scope or engine changes — gaps are reported and fixed in the owning package; no iOS, Windows or cloud build; distributed workers, GPU/VRAM scheduling, portable state beyond the bundle and natural-language configuration stay in the post-1.0 Later phase (Q284); no schedules, monitoring or backup schedule enabled by default; no live calls, credentials, paid spend or remote deployment without explicit owner authorization; no compatibility claim beyond verified results.

## Scope

Allowed files and tools before parallel work:

- A new versioned contract `docs/contracts/release-contracts.md` recording, before parallel work: artifact layout, signing and checksum rules, SBOM format, package and systemd unit expectations, backup/restore and upgrade/downgrade procedures, degraded-mode behaviour, offline-mode definition, project-bundle export/import format, release-gate checklist from Q185, documentation set from Q186 and the Hermes migration report format.
- Release tooling and packaging files, systemd unit, install/upgrade/restore scripts, SBOM and checksum generation, and a release checklist run; documentation updates under `docs/`; CLI additions for bundle export/import and migration preview/report where the contract requires them.
- Recorded fixtures with disposable installations, synthetic projects, canaries and a disposable Hermes fixture; CI workflow additions for packaging, upgrade/restore and migration checks; no default-CI live provider call.
- Edits to this brief, [`docs/packages/README.md`](../README.md), the roadmap, work plan, Gate E status and new ADR(s).
- Tools: local Rust/Node/SQLite/Git toolchain, Linux packaging tools, local systemd or user-service test environment, local disposable Hermes fixture, local fixtures, secret-scan and license checks. Live-provider or remote-infrastructure runs need separate owner authorization and cost ceilings.

Scope items, each budgeted separately:

1. **Release contract, fixture-backed end-to-end scenario suite and readiness matrix (first slice).** Deliver `docs/contracts/release-contracts.md`, a fixture-backed scenario suite covering coding, smart home, SSH and browser dry runs plus registration of the remaining live/manual evidence, and a release readiness matrix mapping every Q185 gate and Q186 document to its evidence source. No packaging, no live calls, no independent review sign-off yet.
2. **Packaging, signing, SBOM and fresh installation.** Build the Linux package and systemd service, sign artifacts, generate SBOM and checksums, and prove fresh installation on a Linux host with the documented quickstart.
3. **Upgrade, restore, downgrade refusal and disaster recovery.** Upgrade from the previous release with backup and restore; demonstrate a refused downgrade without restore; create a consistent encrypted whole backup, restore into an empty installation, and simulate the four degraded modes with no backup schedule running unless the owner enables it.
4. **Offline mode and portable project bundle.** Exercise the offline-mode release scenario (local-only policy, no network) and project-bundle export/import without secrets or active leases; verify a fork/replay check has no live side effect.
5. **Hermes migration (Q135).** On a disposable Hermes fixture: read-only inventory, compatibility preview, selective import, validation, gap report, discard and coexistence; no secret transfer, no automatic schedule activation, no project leakage and renewed MCP authorization; preserve origin and migration history without changing the source installation.
6. **Independent reviews, load and recovery tests, manual checks and documentation.** Independent security and architecture review reports before Gate E, load and recovery test results, owner manual checks on the Linux desktop, doctor release/degraded-mode checks (Round 23), the complete Q186 documentation set with changelog and documented accepted risks, and the manual GitHub repository settings check: uploading `Assets/brand/github/social-preview.png` as the social preview (owner action, not automated or verified by CI; the owner reported it done on 2026-12-26).

## Budget

- First slice (release contract, fixture-backed end-to-end scenario suite and readiness matrix): proposed cap 10 agent-hours, €0 external spend, local fixtures and pinned package downloads only. Stop for owner review at the cap or if external access, credentials, spending, live providers, remote deployment or a new mandatory runtime dependency would be needed.
- Later slices are budgeted separately before work starts; record actual wall-clock time, token use if the runtime exposes it (otherwise say so, do not estimate), cost and untested checks with each Result.
- No slice is authorized by this brief alone before its scope and budget are recorded in the brief. Independent security/architecture reviews and Gate E stay evidence-gated.

The [MVP demonstration is accepted with stated limits](../evidence/WP15/evidence-04.md#mvp-demonstration-acceptance-2026-12-27) (2026-12-27); this closes no package or gate.
