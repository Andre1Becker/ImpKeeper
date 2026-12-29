# 1. Finish chat and first run

[Beta status](beta-release-ready.md) · [Rules](beta-rules.md)

Use [Round 33](../round-33-decisions.md) and [Round 25](../round-25-decisions.md). WP18 result history through 5d and the owner proposal run are inputs, not direct tool execution. Reuse the terminal wizards, activation checks and read-only setup notice. Exit with one resumable first project and a policy-bound chat turn.

| ID | Packages (lead first) | Needs | Deliverable and exit test |
|---|---|---|---|
| H1 | [WP18](../packages/WP18-conversations.md) [WP04](../packages/WP04-runtime-tools.md) | 5d | Define model tool requests versus task proposals. Reject malformed, unsupported and out-of-project calls before execution. |
| H2 | [WP18](../packages/WP18-conversations.md) [WP02](../packages/WP02-security-vault.md) [WP05](../packages/WP05-orchestrator.md) | H1 | Run one allowed read through the task dispatcher. Denial, stop, exhausted budget or stale approval must yield zero effects. |
| H3 | [WP18](../packages/WP18-conversations.md) [WP12](../packages/WP12-interface.md) [WP13](../packages/WP13-live-ui-dashboards.md) | H2 | Show approval, denial and confirmed result in history. Reload and cancel without duplicate calls; show unavailable history on read failure and bound/redact receipts. [Accepted with fixture evidence](../packages/evidence/WP18/chat-03.md#h3-follow-up-result). |
| H4 V | [WP18](../packages/WP18-conversations.md) | H3 | Exercise a follow-up across restart, model change and project switch. Retain a scoped live trace for the changed route, not just a successful proposal. [Live evidence 2026-12-29](../packages/evidence/WP18/records-02.md#live-evidence--h4-follow-up-across-restart-model-change-and-project-switch-2026-12-29). |
| S1 | [WP01](../packages/WP01-foundation.md) [WP02](../packages/WP02-security-vault.md) | setup record | Bind deployment, owner, vault and unlock steps to audited commands. Interrupt and resume without repeating initialization or activating early. |
| S2 | [WP01](../packages/WP01-foundation.md) [WP03](../packages/WP03-provider-adapters.md) [WP06](../packages/WP06-quota-failover.md) | S1 | Bind privacy, provider consent, model and budget. Skip leaves restrictive privacy, no route with visible reason, zero paid budget and fallback off. |
| S3 | [WP01](../packages/WP01-foundation.md) [WP08](../packages/WP08-knowledge-memory.md) [WP09](../packages/WP09-extension-manager.md) | S1 | Bind local root, profile copy/inheritance, indexing filters and disabled extensions. Compare manifest dry-run and interactive results; reject remote roots. |
| S4 | [WP01](../packages/WP01-foundation.md) [WP02](../packages/WP02-security-vault.md) [WP05](../packages/WP05-orchestrator.md) | S3 | Apply effective project/profile autonomy and persistent overrides to new work. Audit changes; never bypass isolation, secret, stop or spend limits. |
| S5 | [WP13](../packages/WP13-live-ui-dashboards.md) [WP01](../packages/WP01-foundation.md) | S2 S4 | Expose guarded step writes, review and activation over the shared contract. Reject stale steps and setup after activation; never echo credentials. |
| S6 | [WP12](../packages/WP12-interface.md) [WP13](../packages/WP13-live-ui-dashboards.md) | S5 | Render first-connect resume, new project/profile, review, doctor and optional first task. Compare UI and CLI on partial and completed installs. [Accepted with fixture evidence](../packages/evidence/WP13/records-03.md#doctor-report-view-result). |
| S7 | [WP01](../packages/WP01-foundation.md) [WP02](../packages/WP02-security-vault.md) [WP03](../packages/WP03-provider-adapters.md) | S6 | Finish read-only doctor coverage for vault, auth metadata, routes, consent and stop. Check strict exit codes, stable IDs and safe remedies without network or writes. |
