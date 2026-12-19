# SynapBench UI workspace

Fixture-backed WP12 shell workspace: shared design system (`@synapbench/design-system`), the read-only browser shell (`@synapbench/web`) and the Tauri 2 / WebKitGTK desktop wrapper (`ui/apps/desktop/src-tauri`) that embeds the same built web bundle. All data is labelled `Local simulation`; the shell makes no provider, model, embedding or network calls and never writes task state, approvals or authority. The typed read-only fixture replay client verifies WP01-compatible HMAC-SHA256 signed cursors and renders explicit resync states for invalid, cross-project, cross-task, future or retention-gap cursors.

## Commands

Run from `ui/`:

- `npm ci` — install pinned dependencies from `package-lock.json`.
- `npm run format:check` / `npm run format` — Prettier check/format.
- `npm run lint` — oxlint (`--deny-warnings`).
- `npm run typecheck` — `tsc --noEmit` (TypeScript 7.0.2).
- `npm test` — Vitest contract/unit/component tests (tokens/CSS parity, contrast including control-boundary cross-surface contrast, WP01 event and cursor binding, fixture replay/resync, layout/shortcuts, fixtures, shell in jsdom, flake policy).
- `npm run policy:check` — fail-closed flake policy validation (`ui/flake-policy.json`, `scripts/flake-policy.mjs`): at most one non-critical quarantined test with a named owner, critical tests never quarantined, `critical` non-empty, all listed titles must exist in the e2e specs and every current e2e title must be covered by `critical` or `quarantined`.
- `npm run build` — typecheck and Vite production build to `ui/dist/web`.
- `npm run preview` — preview the built shell on `127.0.0.1:4173`.
- `npm run test:e2e` — build and run Playwright Chromium checks plus automated axe over all eight palette/appearance themes; includes `e2e/task-views.spec.ts` (shared list, board, timeline and inspector task detail, keyboard switching and axe per theme), `e2e/a11y-hardening.spec.ts` (keyboard-only walkthrough, grouped announcements, 200 % zoom viewport, computed text and control-boundary contrast including the task views, status not colour alone) and `e2e/desktop-parity.spec.ts`, which injects the shared desktop driver (`apps/desktop/smoke/driver.js`) into Chromium. Install Chromium once with `npx playwright install chromium`.
- `npm run desktop:build` — build the web bundle, then `cargo build --release --locked` the Tauri 2 desktop wrapper (own Cargo workspace at `apps/desktop/src-tauri`, WebKitGTK 4.1 and GTK 3 development packages required).
- `npm run desktop:smoke` — launch the release desktop wrapper with the shared parity smoke driver injected (3 runs by default), assert its boot marker and JSON report, sample process-tree memory and write `apps/desktop/smoke/observed-results.json`. On a headless machine without a Wayland session wrap it with `xvfb-run -a`.

## Layout

- `packages/design-system/src/tokens.ts` — semantic token tables (four dark palettes, neutral light theme, fixed status colours, typography, radii, motion). `styles/tokens.css` must match and is checked by `tests/tokens.test.ts`.
- `packages/design-system/src/contrast.ts` — WCAG contrast audit and the Q205 custom-accent AA check.
- `packages/design-system/src/events.ts`, `replay.ts`, `activity.ts`, `fixtures.ts` — typed WP01 event and signed replay cursor contract, gap-free fixture replay with visible resync states, grouped activity whitelist and shared fixture validation.
- `packages/design-system/src/layout.ts`, `shortcuts.ts`, `motion.ts` — layout presets/panels/persistence, configurable shortcuts and motion catalogues.
- `packages/design-system/src/views.ts` — shared read-only task views model: conversation/list/board/timeline view ids, the fixed 16-status board stage mapping with an explicit unknown column, shared task rows, deterministic timeline ordering and recorded UTC span labels.
- `packages/design-system/src/components/` — `StatusPill`, `ActivityPanel`, `Resizer`, `CommandPalette`, `Shell` and `TaskViews` (`TaskViewSwitcher`, `ListTaskView`, `BoardTaskView`, `TimelineTaskView` and the shared inspector `TaskDetailSection`).
- `scripts/flake-policy.mjs`, `flake-policy.json` — validated flake/quarantine policy and its fail-closed checker; loaded by `apps/web/playwright.config.ts` and run by CI.
- `apps/web` — browser entry, fixture scenarios and Playwright tests.
- `apps/desktop/src-tauri` — Tauri 2 release wrapper over `ui/dist/web` (minimal Rust `main.rs`, `tauri.conf.json`, committed `Cargo.lock`, local fixture smoke hook); no plugins, no network capability, no bundle/installer.
- `apps/desktop/smoke` — shared parity smoke driver (`driver.js`), Node smoke harness (`run-smoke.mjs`) and the recorded release measurements (`observed-results.json`). The driver runs 66 shared checks, including the task-view switcher, list, board, timeline, shared selection/inspector and preservation across layout presets.
- `licenses/` — bundled font/icon licence texts; see `THIRD_PARTY_NOTICES.md`.

Contract and decision records: [`docs/contracts/interface-contracts.md`](../docs/contracts/interface-contracts.md), [`docs/adr/0059-wp12-design-system-shell.md`](../docs/adr/0059-wp12-design-system-shell.md), the signed replay fixture binding in [`docs/adr/0060-wp12-fixture-replay-binding.md`](../docs/adr/0060-wp12-fixture-replay-binding.md), the desktop wrapper, shared smoke parity and release measurements in [`docs/adr/0061-wp12-desktop-web-parity.md`](../docs/adr/0061-wp12-desktop-web-parity.md), and the accessibility hardening, computed contrast audit and flake policy in [`docs/adr/0062-wp12-accessibility-ci-hardening.md`](../docs/adr/0062-wp12-accessibility-ci-hardening.md), the shared task views (list, board, timeline and inspector detail) in [`docs/adr/0063-wp12-shared-task-views.md`](../docs/adr/0063-wp12-shared-task-views.md), and the source-labelled ETA presentation (one local clock time on the 5-minute grid, reason text while waiting or paused, separate known quota reset, inspector-only agent hint, client-side countdown) in [`docs/adr/0064-wp12-eta-presentation.md`](../docs/adr/0064-wp12-eta-presentation.md). The ETA model lives in `packages/design-system/src/eta.ts` with the Rust-generated golden envelopes in `packages/design-system/tests/fixtures/eta-rust-golden.json`.
