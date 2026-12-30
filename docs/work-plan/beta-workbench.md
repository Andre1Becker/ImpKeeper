# 4. Complete the Linux user journey

[Beta status](beta-release-ready.md) · [Rules](beta-rules.md)

Before Phase 4, compare the [WP12 redesign study](../packages/details/WP12-redesign.md) and choose a visual direction. Keep U7 validation and its prerequisites. Check [user-selected panels](../round-34-decisions.md) with all optional panels hidden: project, approvals, run state and stop must remain reachable without changing authority.

Start independent [interface](interface.md) work against stable API shapes only. Exit with the packaged service driving the Workbench, not fixture data. Verify [ETA](eta-display.md) sources before displaying history.

| ID | Packages (lead first) | Needs | Deliverable and exit test |
|---|---|---|---|
| U1 | [WP12](../packages/WP12-interface.md) [WP13](../packages/WP13-live-ui-dashboards.md) | H3 B4 | Close replay gaps on disconnect, cursor expiry and revocation. Keep pending approvals and steering consistent without repeating a command. |
| U2 | [WP04](../packages/WP04-runtime-tools.md) [WP13](../packages/WP13-live-ui-dashboards.md) [WP12](../packages/WP12-interface.md) | C1 U1 | Produce bounded redacted diffs in the service and replay them in the live view. A denied file produces no preview. |
| U3 | [WP13](../packages/WP13-live-ui-dashboards.md) [WP12](../packages/WP12-interface.md) [WP02](../packages/WP02-security-vault.md) | U1 | Bind vault lock/unlock, grants, device and policy controls. Verify masking, confirmation, audit and refusal on revoked sessions. |
| U4 | [WP13](../packages/WP13-live-ui-dashboards.md) [WP12](../packages/WP12-interface.md) | D3 U1 | Bind provider, model, quota, extension, project and profile management. Reject stale writes and show authoritative read-back after changes. |
| U5 | [WP13](../packages/WP13-live-ui-dashboards.md) [WP12](../packages/WP12-interface.md) | C2 C6 D6 | Render context, compression compatibility, subagents, waits, ETA and analytics. Drill down, compare, filter and export without leaking another project. |
| U6 | [WP12](../packages/WP12-interface.md) [WP13](../packages/WP13-live-ui-dashboards.md) | D11 | Show the recommendation in the composer; test override, unavailable estimates and no silent model change. |
| U7 V | [WP12](../packages/WP12-interface.md) | U3 U5 | Run the Round 28 study and visual decision before changing levels. Keep Workbench default; preserve Focus and Control Center presets. |
| U8 | [WP12](../packages/WP12-interface.md) | U7 | Apply decided presentation levels and contextual surfacing. Verify discoverability, reset and no hidden critical control or permission change. |
| U9 V | [WP12](../packages/WP12-interface.md) [WP13](../packages/WP13-live-ui-dashboards.md) | U2 U4 U6 U8 | Check keyboard, zoom, both themes, accessibility, WebKit and desktop parity. Disconnect a running browser over LAN TLS; verify recovery, replay and revocation. |
| U10 | [WP01](../packages/WP01-foundation.md) [WP09](../packages/WP09-extension-manager.md) [WP13](../packages/WP13-live-ui-dashboards.md) | D7 U4 | Complete doctor checks for extension integrity, FTS5, workers/MCP and asset compatibility. A broken installation fails with actionable diagnostics. |
| U11 V | [WP15](../packages/WP15-integration-release.md) [WP08](../packages/WP08-knowledge-memory.md) [WP09](../packages/WP09-extension-manager.md) [WP10](../packages/WP10-telemetry-analytics.md) [WP11](../packages/WP11-adaptive-router.md) [WP12](../packages/WP12-interface.md) [WP13](../packages/WP13-live-ui-dashboards.md) | U9 U10 C8 | Review D coverage, live ranking and retrieval, canaries, retention and interface evidence. Record any missing full-package checks separately from beta eligibility. |
