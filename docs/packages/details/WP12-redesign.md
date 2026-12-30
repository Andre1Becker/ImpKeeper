# WP12 design study before Phase 4

## V1 workday study

[Open the new comparison](../../../prototypes/wp12/v1.html). [Owner amendment](../../round-34-decisions.md): replace the level selector with Settings → Layout. Retain Studio, Journal, Inbox, Board and Atlas (Q357); omit Duet. Compare those five views over shared project fixtures. Use existing local fonts and branding only. Limit edits to this study, its brief, the decision and Phase 4 planning links; no product changes. Budget: one local browser pass plus fixes, under six hours, €0 external spend. Check project and draft isolation, chat and profile creation, switching, scoped approvals, stop, layout, statistics and narrow screens. No production or CI evidence.

Q357 local Chromium check at 1440 and 390 px: five views, keyboard wrap, draft retention and Atlas chat opening passed.

Historical baseline c312632: local Chromium checked six variants across Chats, Agents, Tools, Stats and Settings at 1440 × 900 and 390 × 900: 60 screens without detected horizontal page overflow. Exercised Atlas and Board navigation, agent switch, project drafts, Duet send, approval dismissal/deny/allow, custom layout, creation, history range, stop and reset. The first Atlas click failed because the pressed transform displaced the target; excluded map nodes and passed the corrected run. Sample inventory and historical stats are illustrative. No model replies, real changes, durable settings, full accessibility or engine parity claims.

## First study (superseded)

Owner requested a visual reset. Compare three hierarchies for the same Tidepool change: Studio (conversation and inspector), Journal (inline review), Dispatch (agent handoffs). The existing boxed fixture competes with the conversation; the separate live pairing screen is not a connected workspace. Neither is modified.

Scope: local `prototypes/wp12/redesign.html`, existing fonts, this brief and Phase 4 links. One offline browser pass, no external spend, under six agent-hours. Compare both themes, all four levels, narrow layout, draft retention, an approval, denial, stop, reset, keyboard navigation and contextual motion. No real commands, persistence or authority. Workbench remains the default. Choose a direction or mix before deriving shared design tokens. Open [the local prototype](../../../prototypes/wp12/redesign.html) in a browser. Use the bottom bar or arrow keys, then try Chat, deny the edit and reset to see the file chip return. Use the theme button to lock a theme across designs. Notes are local and do not request an agent response.

Local Chromium: 48 combinations (3 directions × 4 levels × 2 themes × 390/1440 px), no horizontal viewport overflow or switcher overlap. Exercised Escape, deny, switch with draft, reset, approve, stop and reload. No CI, native accessibility, live or owner preference evidence. External spend €0; tokens unavailable.

This exploratory comparison does not close Round 28, U7, U8 or Gate D.
