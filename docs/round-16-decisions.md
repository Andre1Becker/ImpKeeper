# Round 16 — Mobile companion visual selection

On 2026-12-17 the owner answered the final visual question (global Q227) with "empfehlung", selecting the recommended layout/density option A from the [mobile layout and density study](../prototypes/wp16/mobile-study.html). This round records the selection only; it authorizes no implementation, package scope or budget beyond the proposed WP16 brief.

| Question | Source | Decision |
|---|---|---|
| Q227 | Accepted owner selection (interview Q227, owner answered "empfehlung") | Use **A — Quiet compact** as the mobile companion layout and density direction for WP16: slim project/state header, document-style conversation, collapsed activity lines, compact approval card with sheet-based details, bottom navigation to Tasks and Approvals (badge), always-reachable hold-to-stop control, and full-screen read-only code/diff. The study's Relay palette roles and typography come from the Round 11 design system; study tokens are not final semantic tokens. |

## Amendments and boundaries

- Q227 resolves Q226's study: option A is selected over B (Airy reader) and C (Instrumented). Round 11 palette families, typography, motion and status-not-by-colour-alone rules stay in force; B/C remain rejected study options, not presets.
- The study file remains fixture-only simulation evidence; screenshots and state checks are not contrast, WCAG, React Native or device evidence. The owner choice is recorded here and in the [WP16 brief](packages/WP16-mobile-companion.md).

## Planned acceptance checks (not results)

- Mobile companion (Q227): In the WP16 fixture-backed slice, verify the Quiet compact layout: conversation-first single column, slim project/state header, compact approval card opening a review sheet, collapsed activity rows, bottom navigation to Tasks and Approvals badge, always-reachable hold-to-stop, and full-screen read-only code/diff. Verify shared token roles match the web shell and that no web-shell React component is imported. Real contrast, accessibility and device checks remain for the slice gate.
