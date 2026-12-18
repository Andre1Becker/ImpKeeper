# SynapBench UI workspace

Fixture-backed WP12 shell workspace: shared design system (`@synapbench/design-system`) and the read-only browser shell (`@synapbench/web`). All data is labelled `Local simulation`; the shell makes no provider, model, embedding or network calls and never writes task state, approvals or authority. The typed read-only fixture replay client verifies WP01-compatible HMAC-SHA256 signed cursors and renders explicit resync states for invalid, cross-project, cross-task, future or retention-gap cursors.

## Commands

Run from `ui/`:

- `npm ci` — install pinned dependencies from `package-lock.json`.
- `npm run format:check` / `npm run format` — Prettier check/format.
- `npm run lint` — oxlint (`--deny-warnings`).
- `npm run typecheck` — `tsc --noEmit` (TypeScript 7.0.2).
- `npm test` — Vitest contract/unit/component tests (tokens/CSS parity, contrast, WP01 event and cursor binding, fixture replay/resync, layout/shortcuts, fixtures, shell in jsdom).
- `npm run build` — typecheck and Vite production build to `ui/dist/web`.
- `npm run preview` — preview the built shell on `127.0.0.1:4173`.
- `npm run test:e2e` — build and run Playwright Chromium checks plus automated axe over all eight palette/appearance themes. Install Chromium once with `npx playwright install chromium`.

## Layout

- `packages/design-system/src/tokens.ts` — semantic token tables (four dark palettes, neutral light theme, fixed status colours, typography, radii, motion). `styles/tokens.css` must match and is checked by `tests/tokens.test.ts`.
- `packages/design-system/src/contrast.ts` — WCAG contrast audit and the Q205 custom-accent AA check.
- `packages/design-system/src/events.ts`, `replay.ts`, `activity.ts`, `fixtures.ts` — typed WP01 event and signed replay cursor contract, gap-free fixture replay with visible resync states, grouped activity whitelist and shared fixture validation.
- `packages/design-system/src/layout.ts`, `shortcuts.ts`, `motion.ts` — layout presets/panels/persistence, configurable shortcuts and motion catalogues.
- `packages/design-system/src/components/` — `StatusPill`, `ActivityPanel`, `Resizer`, `CommandPalette` and `Shell`.
- `apps/web` — browser entry, fixture scenarios and Playwright tests.
- `licenses/` — bundled font/icon licence texts; see `THIRD_PARTY_NOTICES.md`.

Contract and decision record: [`docs/contracts/interface-contracts.md`](../docs/contracts/interface-contracts.md) and [`docs/adr/0059-wp12-design-system-shell.md`](../docs/adr/0059-wp12-design-system-shell.md), with the signed replay fixture binding in [`docs/adr/0060-wp12-fixture-replay-binding.md`](../docs/adr/0060-wp12-fixture-replay-binding.md).
