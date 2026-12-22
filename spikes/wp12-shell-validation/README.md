# WP12 shell-validation spike — React stack and editor choice on Linux WebKit

**Question (Given/When/Then).** Given one Vite/React/TypeScript page using Tailwind CSS, Radix Dialog/Tooltip, Motion, TanStack Query and Zustand, and one lazy-loaded editor/diff comparison page (Monaco 0.58 vs CodeMirror 6), when both run in headless Chromium 159 and in a real Tauri 2 / WebKitGTK release wrapper on Linux, then the stack must complete keyboard, focus, Esc, reduced-motion and axe checks in both engines, and the editor measurements must isolate per-editor lazy chunks and produce a defensible CodeMirror-vs-Monaco choice under ADR 0012.

**This is not the WP12 product shell.** It is a throwaway validation harness for the first ordered item of the owner-approved [WP12 shell slice](../../docs/packages/evidence/WP12-interface-slices.md#shell-slice--workbench-shell-over-wp01-contracts). It has no design system, real authorization, product API, WP01 event binding, live provider call, credential or network egress. Results feed [ADR 0035](../../docs/adr/0035-wp12-shell-stack-and-editor-validation.md).

**Environment (2026-12-17).** Linux 7.3.6 (x86_64), headless Wayland output (`WAYLAND_DISPLAY=wayland-1`, `WEBKIT_DISABLE_COMPOSITING_MODE=1`). Chromium 159.0.0.0 via Playwright 1.65.2 (headless). Tauri crate 2.13.1 / WebKitGTK 2.54.3 (User-Agent `AppleWebKit/605.1.15 ... Version/60.5 Safari/605.1.15`), built with `cargo build --release` (no bundling) and launched on the Wayland session. Node 26.13.1, npm 11.20.0, Vite 8.4.4, React 19.3.1, TypeScript 7.0.2, Tailwind CSS 4.3.5, Radix Dialog 1.3.5 / Tooltip 1.5.0, Motion 15.0.3, TanStack Query 5.108.7, Zustand 5.1.0, axe-core 4.14.1, Monaco 0.58.0, CodeMirror 6 (`codemirror` 6.0.2, `@codemirror/merge` 6.13.0, `@codemirror/language` 6.13.1, `@lezer/highlight` 1.2.5). Versions are pinned in `web/package.json` and `web/package-lock.json`. Three runs per engine and configuration; medians reported.

**Files.**

- `web/` — Vite app: `src/components/StackView.tsx` (Zustand layout store, TanStack Query fixture fetch, Radix Dialog/Tooltip, Motion panel, Ctrl+K/Esc handling, axe run), `src/components/EditorView.tsx` (lazy `import()` of one editor, 800-line edit or 1000-line diff fixture, axe run), `src/editors/monaco.ts` and `src/editors/codemirror.ts` (isolated lazy entry chunks), `src/fixture.ts` (deterministic 800/1000-line JavaScript fixture).
- `src-tauri/` — minimal Tauri 2 wrapper (`frontendDist: ../web/dist`, runtime `SPIKE_*` environment selects mode/editor/view/API/name, CSP `null` for the loopback report only, `bundle.active: false`).
- `fixture_server.py` — loopback server for `dist/`, `/fixture.json`, `POST /report` and request logging.
- `run_browser.cjs` — Playwright Chromium runner (also emulates `prefers-reduced-motion: reduce` for the reduced-motion control).
- `run_bench.py` — starts the fixture server, runs Chromium and Tauri/WebKitGTK 3× per configuration, analyses the Vite manifest for isolated bundle sizes and writes `observed-results.json`.
- `observed-results.json` — raw runs, medians, engine User-Agents, bundle breakdown, axe findings and error counts.

## Run

```bash
cd spikes/wp12-shell-validation/web
npm ci
npm run build
cd ../src-tauri
cargo build --release
cd ..
python3 run_bench.py
```

Port `18766` must be free. The Tauri wrapper requires the Wayland session environment (`XDG_RUNTIME_DIR=/run/user/1000`, `WAYLAND_DISPLAY=wayland-1`, `DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus`, `GDK_BACKEND=wayland`) which `run_bench.py` sets.

## Results

**Errors and interaction checks.** All 33 runs (5 configurations × 3 runs × 2 engines plus 3 reduced-motion Chromium runs) reported zero page errors and zero console errors. In both engines the stack view passed: Ctrl+K opens the Radix dialog and moves focus into its input; Esc closes only the dialog and leaves the panel state unchanged; the tooltip opens on keyboard focus; the panel collapses from 280 px to 64 px with the animation visible mid-way (median 200.8 px Chromium, 210.8 px WebKitGTK). With `prefers-reduced-motion: reduce`, the panel jumps 280 → 64 px with no intermediate width (`panelAnimated: false`). Automated axe checks (WCAG 2.0/2.1/2.2 A/AA tags) reported 0 violations on the stack view in both engines (16 passing rule groups, 1 incomplete item requiring manual review).

**Bundle sizes (isolated lazy chunks from the Vite manifest; main initial load excludes both editors).**

| Chunk group | Raw bytes | Gzip bytes | Files |
|---|---:|---:|---|
| Shell main initial | 450,546 | 145,333 | `index-*.js`, `index-*.css`, `rolldown-runtime-*.js` |
| CodeMirror 6 (lazy) | 528,814 | 173,693 | `codemirror-*.js` |
| Monaco 0.58 (lazy) | 3,234,055 | 818,961 | `monaco-*.js`, `monaco-*.css`, `editor.worker-*.js`, JavaScript language chunk |

Monaco is 6.1× CodeMirror raw and 4.7× gzip. Neither editor chunk is in the main initial load, and neither editor load contains the other editor's chunk. (`axe-core` and Motion layout-feature chunks are additional lazy chunks; `axe-core` is used only by these checks and is not part of the shell runtime.)

**Editor timings and DOM (median of 3 runs; 800-line edit / 1000-line diff fixture).**

| Metric | Monaco Chromium | Monaco WebKitGTK | CodeMirror Chromium | CodeMirror WebKitGTK |
|---|---:|---:|---:|---:|
| Lazy chunk load (ms) | 132.4 | 128.0 | 27.8 | 35.0 |
| Mount (edit, ms) | 37.2 | 56.0 | 9.7 | 11.0 |
| `setValue` 800 lines (ms) | 5.5 | 9.0 | 22.7 | 29.0 |
| DOM nodes (edit) | 186 | 303 | 213 | 213 |
| Diff mount, 1000 lines (ms) | 60.8 | 89.0 | 22.3 | 30.0 |
| DOM nodes (diff) | 384 | 620 | 529 | 529 |
| axe violations (edit / diff) | 0 / 2 | 0 / 2 | 0 / 0 | 0 / 0 |

**Accessibility findings.** Monaco's edit view passes axe without extra configuration; its diff editor reports 2 violations in both engines: an unnamed diff input (`aria-input-field-name` in Chromium, `label` in WebKitGTK) and one low-contrast diff token (`.mtk8`). CodeMirror passes axe in edit and diff only after configuring a dark theme, a contrast-checked `HighlightStyle` for syntax tokens, an `aria-label` on the content, `tabIndex = 0` on the scrollable `.cm-scroller` and a merge view with the same extensions on both panes; without those its default light token style produced 42 contrast violations and the unnamed/unfocusable scroll region produced two more.

**Validation wrapper build.** The Tauri release validation wrapper binary is 12,651,312 bytes and `web/dist` totals 4.8 MiB including the check-only `axe-core` chunk. These are validation-wrapper build observations, not product shell footprint or startup/memory measurements.

## What was measured vs. not measured

Measured: same built page driven in real headless Chromium 159 and a real Tauri 2.13.1/WebKitGTK 2.54.3 release wrapper; interaction/keyboard/focus/Esc/tooltip/panel/reduced-motion checks; automated axe checks; isolated per-editor lazy chunk sizes from the Vite manifest plus runtime loaded-resource lists in Chromium; editor mount, full-document replacement, diff mount and DOM node counts; zero console/page errors.

Not measured / limits:

- Single host, synthetic workload, 3 runs; timing variance is not statistically characterized.
- Tauri ran with compositing disabled on a headless Wayland output; no physical display, GPU compositing, OS-level keyboard delivery, native zoom, screen-reader or assistive-technology testing. Axe is automated evidence, not WCAG 2.2 AA conformance.
- Tauri's embedded assets do not appear in `performance.getEntriesByType('resource')`, so WebKitGTK resource lists are empty; bundle sizes come from the Vite manifest, not runtime network measurement.
- No memory, startup-time or responsiveness measurement of the product shell (ADR 0012 still requires release measurements on real hardware for the shell).
- Terminal (`xterm.js`) bundles and editor worker loading under WebKitGTK were not re-measured; lazy-loading of any terminal bundle remains a WP13 terminal-slice requirement.
- This harness is throwaway; it does not integrate WP01 contracts, the WP12 design system or any real authorization.

## Verdict: VALIDATED (local fixture scope)

### What worked

- The proposed React/TypeScript/Vite + Tailwind/Radix/Motion/TanStack Query/Zustand stack built with strict TypeScript and ran with zero page/console errors in both Chromium and Tauri/WebKitGTK, passing keyboard shortcut, focus, dialog Esc, tooltip, panel animation, reduced-motion and automated accessibility checks in both engines.
- Both editors lazy-loaded as isolated chunks without entering the main bundle or each other's chunk; the main initial load stays at 145 kB gzip.
- CodeMirror 6 reaches 0 axe violations in edit and diff in both engines with explicit theming and ARIA, and is 4.7× smaller gzip and 4–5× faster to load and mount than Monaco.
- Monaco's edit view is fast at full-document replacement (9 ms WebKitGTK) and passes axe unmodified, but its diff editor carries two axe violations in both engines.

### What didn't / limits

- CodeMirror does not pass axe out of the box: it needs an explicit dark theme, contrast-checked token `HighlightStyle`, content `aria-label` and focusable scroller configured as part of the design system.
- Monaco diff editor has unnamed input controls and a contrast violation that would need internal-DOM mitigation before meeting the shell's accessibility bar.
- These are fixture/browser-webview measurements only; native screen-reader, OS keyboard and product release resource measurements remain open.

### Surprises

- CodeMirror's diff DOM count (529) is higher than Monaco's in Chromium (384) and lower than Monaco's in WebKitGTK (620); DOM node count alone did not predict engine performance.
- Monaco's extra weight includes a 341 kB worker and 101 kB CSS chunk, so its real lazy cost is higher than the editor chunk alone.

### Recommendation for the real build

- Adopt **CodeMirror 6** as the shell's preview/diff/editor component, loaded lazily on first use, with its contrast-checked `HighlightStyle`, dark theme, `aria-label` and focusable scroller owned by the shared design system (recorded in [ADR 0035](../../docs/adr/0035-wp12-shell-stack-and-editor-validation.md)).
- Do not ship Monaco by default; keep it as a documented fallback only if very large editable documents become a measured bottleneck, and require fixing its diff accessibility violations first.
- Treat the validation stack versions as pinned directions for the real TypeScript workspace; repeat accessibility and release resource measurements on the product shell per ADR 0012 before claiming resource or WCAG conformance.
