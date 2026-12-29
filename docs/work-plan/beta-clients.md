# 5. Additional clients and optimization

[Beta status](beta-release-ready.md) · [Rules](beta-rules.md)

Plan the full tracks before final WP15 sign-off. For this proposed Linux cut, rows marked **optional** may move past beta only under the [exclusion rule](beta-rules.md#how-to-run-the-plan). They remain in their owning packages. Do not start WP14 before WP08–11 meet their prerequisites.

| ID | Packages (lead first) | Needs | Deliverable and exit test |
|---|---|---|---|
| A1 | [WP17](../packages/WP17-activity-office-achievements.md) [WP13](../packages/WP13-live-ui-dashboards.md) | U1 | Bind the existing Office and achievements projections to live scoped events. Reconnect and replay without duplicate unlocks; test reduced motion and privacy. |
| A2 optional | [WP16](../packages/WP16-mobile-companion.md) [WP13](../packages/WP13-live-ui-dashboards.md) | U1 | Freeze Android contract and shared fixtures. Pair by one-time QR over HTTPS; reject wrong origin and revoked durable sessions without restoring withdrawn re-auth steps. |
| A3 optional | [WP16](../packages/WP16-mobile-companion.md) | A2 | Stream chat, tasks, approvals and stop on Android. Exercise disconnect, denied controls and resync against the same service. |
| A4 optional | [WP16](../packages/WP16-mobile-companion.md) | A3 | Protect stale read-only cache and purge on revocation. Test explicitly enabled self-hosted notifications with no sensitive payload and default off. |
| A5 optional | [WP16](../packages/WP16-mobile-companion.md) [WP17](../packages/WP17-activity-office-achievements.md) | A1 A4 | Verify Office and achievement parity, signed APK build, accessibility, device smoke and CI. No Android support claim without device evidence. |
| O1 optional | [WP14](../packages/WP14-self-optimization.md) | U11 D8 | Version Suggest-only proposals with source, evidence and diff. Prevent auto-adoption and changes to instructions, security or isolation. |
| O2 optional | [WP14](../packages/WP14-self-optimization.md) | O1 | Compare suggestions on held-out tasks; test approve, reject, defer, disable, regression detection and rollback to the prior version. |
| O3 optional | [WP14](../packages/WP14-self-optimization.md) | O2 | Extend checks from skills to project instructions, knowledge and tool guidance. Reject untrusted promotions and demonstrate unchanged authority. |
| X1 optional | [WP09](../packages/WP09-extension-manager.md) | D3 | Stage Git/registry fetching and SDK compatibility tests. Reject unpinned updates, verify provenance and rollback before enabling distribution. |
| X2 optional | [WP11](../packages/WP11-adaptive-router.md) | D10 | Evaluate System 1 assistance against rules and history under identical budgets. Do not ship it on inconclusive results. |
