# ADR 0035 — Validate the shared UI stack and choose CodeMirror 6 for editor and diff views

- Status: accepted 2026-12-17; records the first sub-slice of the owner-approved [WP12 shell slice](../packages/evidence/WP12-interface-slices.md#shell-slice--workbench-shell-over-wp01-contracts), owner accepted 2026-12-18 under the standing owner approval based on local fixture/build evidence and remote CI run 50078291496 on `faa25ff`
- Decision scope: WP12 shell sub-slice 1 (stack validation, editor/diff component choice); no product shell code or gate closure

## Context

Round 2 Q19 directs a shared React/TypeScript UI with Vite, Tailwind, Radix, Motion, TanStack Query and Zustand, and defers the editor choice between Monaco and CodeMirror to WP12 under Linux WebKit. [ADR 0012](0012-ui-resource-measurement.md) requires lazy loading and tree-shaking of editor, diff and terminal bundles and release resource measurements before resource claims; the WP00 2f spike left the editor choice open and the React library stack unvalidated. The owner-approved shell slice lists stack and editor validation as its first ordered item, before parallel work.

A local validation spike ([`spikes/wp12-shell-validation/`](../../spikes/wp12-shell-validation/README.md)) exercised the stack and both editors on one fixture in headless Chromium 159 and in a Tauri 2.13.1 / WebKitGTK 2.54.3 release wrapper on Linux (three runs per engine and configuration; 33 runs, zero page/console errors).

## Decision

- **Stack validated for the shell workspace:** Vite 8.4.4, React 19.3.1, TypeScript 7.0.2 (strict, `tsc --noEmit` gate), Tailwind CSS 4.3.5, Radix Dialog 1.3.5/Tooltip 1.5.0, Motion 15.0.3, TanStack Query 5.108.7 and Zustand 5.1.0 run together with zero page/console errors and pass keyboard shortcut (Ctrl+K), dialog focus, Esc-only dismissal, tooltip-on-focus, panel animation, reduced-motion (no animation) and automated axe checks (0 violations) in both Chromium and Tauri/WebKitGTK. Versions stay pinned in the real workspace's lockfile; Node/npm tooling stays build-time only and does not become a mandatory runtime dependency (ADR 0011).
- **CodeMirror 6 is the editor/diff/preview component** for the shared shell, loaded lazily on first use as its own chunk. It is adopted with an explicit dark theme, a contrast-checked `HighlightStyle` for syntax tokens, `aria-label` content attributes and a focusable scroll region as part of the design system; with that configuration it reaches 0 axe violations in edit and diff in both engines and 213/529 DOM nodes (identical across engines).
- **Monaco 0.58 is not shipped by default.** It loads and edits correctly (5.5 ms Chromium / 9 ms WebKitGTK for 800-line replacement; 0 axe violations in edit), but its isolated lazy cost is 3,234,055 bytes raw / 818,961 gzip (including a 341 kB worker and 101 kB CSS) versus CodeMirror's 528,814 raw / 173,693 gzip, its lazy load is 4–5× slower and its diff editor reports two axe violations in both engines (unnamed diff inputs and one low-contrast token). It remains a documented fallback only for a measured large-document editing bottleneck, after fixing those accessibility violations.
- **Bundle rule:** the shell's initial bundle must not contain an editor, diff or terminal bundle. In the validation build the main initial load is 450,546 bytes raw / 145,333 gzip while the editor costs 173 kB gzip extra for CodeMirror (Monaco would add 819 kB gzip).
- **Accessibility and measurement boundary:** automated axe checks and container-level keyboard checks are fixture evidence, not WCAG 2.2 AA conformance. Screen-reader, OS keyboard, native zoom, GPU compositing and product-shell release size/startup/memory/responsiveness remain open and must be measured on the real shell under ADR 0012 before any resource or conformance claim.

## Consequences

The shell design system owns the CodeMirror theme, token colours and ARIA/focus configuration; a bare default editor is not acceptable for the accessibility gate. Any later editor change must stay lazy-loaded, justify its bundle increase with measurements and pass the same axe/keyboard checks in Linux WebKit. The validation spike stays disposable and is not linked into the product workspace; its measurements are local fixture/build evidence only.
