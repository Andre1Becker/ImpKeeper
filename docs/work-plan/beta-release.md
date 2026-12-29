# 6. Build and decide

[Beta status](beta-release-ready.md) · [Rules](beta-rules.md)

Use the [release checks](development-release.md) and [WP15 brief](../packages/WP15-integration-release.md). Prepare R1 before parallel packaging or integration work. R1–R11 can prepare evidence; R12 is the beta decision, not final WP15 acceptance.

| ID | Packages (lead first) | Needs | Deliverable and exit test |
|---|---|---|---|
| R1 | [WP15](../packages/WP15-integration-release.md) | U11 A1 H4 | Version the release contract, freeze included routes/platforms and list exclusions. Map every Q185 check and Q186 document to an owner, evidence location and blocker. Define the prior upgrade source and resolve Q284 scope. |
| R2 | [WP15](../packages/WP15-integration-release.md) [WP04](../packages/WP04-runtime-tools.md) | R1 | Run coding, smart-home, SSH and browser end-to-end dry runs on disposable targets. Include denial, cancellation and uncertain-effect reconciliation; inventory required live checks separately. |
| R3 | [WP15](../packages/WP15-integration-release.md) [WP12](../packages/WP12-interface.md) | R1 | Build a locked Linux tarball, CLI, web assets and user systemd unit. Test foreground and user-service starts, clean removal and version mismatch refusal. |
| R4 | [WP15](../packages/WP15-integration-release.md) [WP02](../packages/WP02-security-vault.md) | R3 | Create a consistent encrypted database, artifact and configuration backup. Restore into an empty installation; reject corruption and test vault recovery with schedules off. |
| R5 | [WP15](../packages/WP15-integration-release.md) [WP01](../packages/WP01-foundation.md) | R4 | Upgrade the designated predecessor after backup. Verify migrations, replay and doctor, refuse unsupported downgrade and roll back using old binary plus restore. |
| R6 | [WP15](../packages/WP15-integration-release.md) [WP05](../packages/WP05-orchestrator.md) [WP06](../packages/WP06-quota-failover.md) | R4 | Simulate provider outage, locked vault, storage failure and UI loss. Verify wait/failover, credential wait, read-only refusal and continued headless work respectively under load. |
| R7 | [WP15](../packages/WP15-integration-release.md) [WP01](../packages/WP01-foundation.md) | R1 | Preview a disposable Hermes install read-only, select, validate, import or discard. Preserve provenance and coexistence; no source mutation, copied secrets, active schedules or inherited MCP grants. Bind setup skip. |
| R8 | [WP15](../packages/WP15-integration-release.md) | R2 R5 R6 R7 | Finish Q186 documentation, changelog, ADR links, support limits, risk register, notices, disclosure and contributor checks. Follow the quickstart on a clean host. |
| R9 V | [WP15](../packages/WP15-integration-release.md) [WP02](../packages/WP02-security-vault.md) | R8 | Independent security and architecture reviews of the frozen scope, including sandbox, vault, remote access, restore and migrations. Fix findings in owning packages and recheck affected paths. |
| R10 | [WP15](../packages/WP15-integration-release.md) | R9 | Freeze candidate SHA and prerelease version. Require green CI, license and secret gates, SBOM, provenance, signed artifacts and verified checksums. Reject a tampered copy. |
| R11 V | [WP15](../packages/WP15-integration-release.md) [WP18](../packages/WP18-conversations.md) [WP13](../packages/WP13-live-ui-dashboards.md) | R10 | Install the exact artifact on clean Linux. Repeat setup, chat, approval, isolation, restart, authorized failover and denial, second-device recovery and restore. Capture redacted traces and compare with uninterrupted execution. |
| R12 V | [WP15](../packages/WP15-integration-release.md) | R11 | Issue a dated Go or No-Go against the [checklist](beta-rules.md#beta-decision-checklist) with candidate digest, reviewer, evidence links, accepted risks and next blocker owner. Stop before publishing. |
