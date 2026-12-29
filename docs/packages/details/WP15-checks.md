# Acceptance tests

[WP15-integration-release](../WP15-integration-release.md)

## Acceptance tests

Every row is exercised on recorded fixtures, a disposable installation or a documented manual step unless labelled build or live; fixture, build and manual evidence stay separate, and nothing here is a result yet.

| Criterion | Observable check |
|---|---|
| End-to-end scenarios (project brief, [work plan](../../work-plan.md)) | Coding, smart home, SSH and browser scenarios run end to end; live/manual evidence is recorded separately from fixture evidence; the release readiness matrix names the evidence source for every scenario. |
| Package, SBOM and checksums ([work plan](../../work-plan/development-release.md), Q185) | The Linux package and systemd service build; artifacts are signed, SBOM generated and checksums verified; fresh installation follows the documented quickstart. |
| Upgrade, restore and downgrade refusal (Q185) | Upgrade from the previous release with backup and restore succeeds; restore into an empty installation works; downgrade without restore is refused; release gates from Q185 are present. |
| Disaster recovery and degraded modes (Q280) | A consistent encrypted whole backup restores into an empty installation; provider outage, locked vault, storage error and UI-down degraded modes behave as defined; no backup schedule runs unless the owner enables it. |
| Offline mode and project bundle (Q284) | Offline-mode scenario runs with local-only policy and no network; project bundle export/import contains no secrets or active leases; fork/replay has no live side effect; deferred post-1.0 items are not claimed as release checks for 1.0. |
| Hermes migration (Q135, [work plan](../../work-plan/extensions-migration.md)) | On a disposable Hermes fixture, source contents are unchanged before and after preview, selective import, discard and completion; no secret transfer, no automatic schedule activation, no project leakage, renewed MCP authorization and a gap report of unsupported items. |
| Reviews, manual checks and documentation (project brief, Q186) | Independent security and architecture review reports exist before Gate E; owner manual checks are recorded (including the manual GitHub social-preview upload from `Assets/brand/github/social-preview.png`, reported done on 2026-12-26); quickstart, installation, remote access, vault recovery, backup/restore, operations runbook, user guide, extension author guide, architecture and ADRs, Hermes migration guide, troubleshooting, security policy and third-party notices are present and link-checked. |
| Contracts and evidence | `docs/contracts/release-contracts.md`, ADR(s), brief result and docs-link checks are updated; every claimed check names the executed command or manual review; default CI makes no live provider call. |
