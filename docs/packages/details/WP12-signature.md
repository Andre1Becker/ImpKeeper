# Signature: default template and layout reference

[Owner decision Q359](../../round-34-decisions.md) · [WP12](../WP12-interface.md) · [WP13](../WP13-live-ui-dashboards.md)

**Use Signature by default. Follow the Agent OS mockup closely in layout, hierarchy and interaction, not just color.** Start a fresh profile and restore visual defaults in Signature. Respect explicit appearance and panel choices. Workbench is the shared workspace, not a competing visual theme. Minimal and Professional were comparison styles; shipping them is not required by this decision.

## Reference screens

- [Home](signature/home.png): left navigation rail with the ImpKeeper wordmark, persistent project and safety bar, prominent task composer, decisions and active work alongside projects, team and recent activity.
- [Studio](signature/studio.png) and [Journal](signature/journal.png): project and chat list, central thread and composer, contextual team and usage inspector; Journal gives the same conversation more reading space.
- [Inbox](signature/inbox.png), [Board](signature/board.png) and [Atlas](signature/atlas.png): decisions across projects with explicit scope, project task lanes and the agent map. Keep navigation consistent; no Duet pane.
- [Mission Control](signature/mission-control.png), [Stats](signature/stats.png) and [Settings](signature/settings.png): use the same shell for operations, analytics and configuration. Let users choose panels in Settings → Layout, not through four near-identical levels.
- [Narrow Home](signature/mobile.png): collapse navigation and stack content. Keep project identity, run state, pending approvals and emergency stop available.

Use the [brand kit](../../brand.md), dark slate surfaces, pink accents, restrained violet highlights, the imp emblem, rounded panels and the reference spacing and type hierarchy. Preserve readable contrast in light and dark appearances. Use the appropriate light-background assets. Do not copy the prototype switcher, Reset control, fictional metrics or simulated behavior into the product.

## Review rule

Compare desktop and web captures against the corresponding screens at matching widths. Check geometry, hierarchy, density, navigation and control placement before color. Record material deviations and their rationale (for example accessibility, responsive reflow or live safety requirements) in the owning brief. Verify project, draft, approval and permission continuity across views. Selection is complete; implementation, live binding and accessibility checks are not.

Source: `prototype/wp12-redesign` at `f458323a66e77d66c1bad9538140d74576db5252`, `prototypes/wp12/agent-os.html`, Signature. Chromium fixture captures at 1440 × 960 and 390 × 900 with only the study footer removed. These files are the portable visual baseline, not evidence of live behavior.
