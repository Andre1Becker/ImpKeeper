# 2f — Linux UI feasibility

**Question (Given/When/Then).** Given one shared web fixture (streaming SSE, a 20,000-row virtualized list, syntax highlighting, a 1,000-line diff, a resize layout, shortcut handling, an xterm.js terminal and Monaco vs CodeMirror with an 800-line JS document), when loaded in a disposable Tauri 2 / WebKitGTK harness and in a Chromium browser, then both engines must run the same workload and produce comparable measurements so editor and shell feasibility can be judged before any product UI work.

**This is not the WP12 product UI.** No design concepts, branding, accessibility audit or product shell are produced here.

**Environment.** Linux 7.3.6 (x86_64), 16 logical CPUs, Hyprland headless Wayland output (`wayland-1`), no physical display used. Chromium 159.0.8154.58 via Playwright 1.65.2 headless. Tauri 2.13.1 / WebKitGTK 2.54.3 (User-Agent `AppleWebKit/605.1.15 ... Version/60.5 Safari/605.1.15`), Tauri binary built in **debug** profile (`cargo build`), launched with `WEBKIT_DISABLE_COMPOSITING_MODE=1` on the same Wayland session. Frontend assets built with Vite 6 production mode (base `./`). Measurements are wall-clock `performance.now()` values from **3 runs per engine, median reported below**. No physical mobile, GPU/accelerated-compositing, font-rendering or OS keyboard comparison was measured.

**Files.**

- `fixture_server.py` — serves the built page and SSE `/stream` (400 chunks at ~3 ms spacing, ~1.2 s total) and stores POSTed reports.
- `web/` — Vite app (`src/main.js`, `src/style.css`, `index.html`): all benchmarks, shared by both engines (`?host=chromium|tauri-webkitgtk`).
- `src-tauri/` — minimal Tauri 2 app loading `web/dist` with `index.html?autorun=1&host=tauri-webkitgtk&api=http://127.0.0.1:18765`.
- `run_browser.cjs` — Playwright Chromium runner (uses `web/node_modules/playwright-core`, executable from local Playwright cache or `/usr/bin/chromium`).
- `run_bench.py` — starts the fixture server, runs Chromium and Tauri/WebKitGTK 3× each, writes `observed-results.json` with raw runs, medians and comparisons.
- `observed-results.json` — raw runs + medians + engine identity + error lists.
- `src-tauri/icons/icon.png` — generated 32×32 placeholder icon required by `tauri::generate_context!`.

## Run

```bash
cd spikes/2f-ui-feasibility/web
npm install
npm run build
cd ../src-tauri
cargo build
cd ..
# requires a Wayland show with WAYLAND_DISPLAY=wayland-1 and /run/user/1000/XDG_RUNTIME_DIR
python3 run_bench.py
```

Port `18765` must be free (8765 was occupied by an unrelated local service during the spike).

## Observed results — 2026-12-16 (median of 3 runs each)

All runs completed with **zero console/page errors** in both engines. Both engines received all 400 stream chunks (3,490 chars) in ~1.23–1.24 s, matching the fixture pacing.

| Metric | Chromium 159 | Tauri/WebKitGTK | WebKit / Chromium |
|---|---:|---:|---:|
| Stream TTFT (ms) | 42.6 | 7.0 | 0.16 |
| Stream total (ms) | 1232.7 | 1239.0 | 1.01 |
| Max frame gap during stream (ms) | 16.8 | 20.0 | 1.19 |
| Virtual list update avg (ms, 20k rows, 16-row window, 18 DOM nodes) | 0.18 | 0.49 | 2.72 |
| Virtual list update p95 (ms) | 0.30 | 1.00 | 3.33 |
| Naive highlight, 800 lines (ms; 2,534 spans / 2,535 nodes) | 11.0 | 17.0 | 1.55 |
| Diff render, 1,000 lines (ms; 1,001 nodes) | 10.8 | 21.0 | 1.94 |
| Monaco mount, 800 lines (ms; 34 DOM nodes) | 42.5 | 62.0 | 1.46 |
| Monaco setValue (ms) | 3.9 | 8.0 | 2.05 |
| CodeMirror mount, 800 lines (ms; 266 DOM nodes) | 18.4 | 22.0 | 1.20 |
| CodeMirror setValue (ms) | 22.2 | 60.0 | 2.70 |
| Resize layout avg (ms) | 0.06 | 0.15 | 2.50 |
| Resize layout max (ms) | 0.30 | 1.00 | 3.33 |
| xterm.js write, 2,000 lines / 188,890 bytes (ms) | 27.1 | 55.0 | 2.03 |
| xterm buffer lines (default scrollback + rows) | 1030 | 1030 | 1.00 |
| Shortcuts: Ctrl+K palette opened / Esc cancelled task | yes / no | yes / no | same |

Build/asset observations:

- `web/dist` totals **5.1 MB** on disk; main JS chunk **4,118,449 bytes** (Vite reported 4,118.27 kB minified, 1,093.92 kB gzip), CSS 135,077 bytes, editor worker 231,288 bytes. The main chunk contains Monaco (full import), CodeMirror, xterm and all shiki/monaco language chunks emitted by Vite; per-editor bundle sizes were not isolated in this harness.
- Tauri debug binary: 201,278,168 bytes (debug symbols included; not a release packaging measurement). No release bundle was built.

## What was measured vs. not measured

Measured: identical page and workload in real Chromium and real Tauri 2/WebKitGTK; streaming deltas, rAF frame gaps, virtualized list updates, naive highlighting, diff DOM render, Monaco vs CodeMirror mount/setValue and DOM node counts, layout resize cost, synthetic shortcut dispatch, xterm write/parse. All runs reported zero errors.

Not measured / limits:
- Single host, single synthetic workload, 3 runs; timing variance not statistically characterized.
- Tauri was a debug build with compositing disabled; no GPU-accelerated rendering, release binary size, startup time or memory comparison (WebKitGTK exposes no `performance.memory`; Chromium reported ~25 MB JS heap).
- Shortcut checks used synthetic DOM `KeyboardEvent`s in both engines; OS-level key delivery, focus trapping and screen-reader/keyboard-only flows are WP12/WP13 work.
- Resize measured a container relayout, not OS window resizing.
- Bundle size per editor was not isolated; both libraries were statically imported into one chunk.
- No accessibility, contrast, zoom, reduced-motion, mobile width or Tauri packaging tests were run.

## Verdict: VALIDATED (fixture scope) — with caveats

### What worked
- The same Vite page and streaming fixture ran end-to-end in both Chromium and the Tauri 2/WebKitGTK harness; each run was repeatable (3/3, zero errors).
- Virtualization kept the DOM at 18 nodes for 20,000 rows in both engines, with sub-millisecond updates in Chromium and ~0.5 ms in WebKitGTK.
- Both editors mounted and edited an 800-line JS document in both engines: CodeMirror mounted faster and has a simpler DOM; Monaco used far fewer DOM nodes (34 vs 266) and was faster at full-document `setValue` in WebKitGTK (8 ms vs 60 ms), at the cost of a large bundle and slower mount.
- xterm.js handled 2,000 lines (~189 KB) in 27 ms (Chromium) / 55 ms (WebKitGTK); Monaco/Monaco-diff workflows look feasible in WebKitGTK for this workload.

### What didn't / limits
- WebKitGTK was roughly 1.2–3.3× slower on DOM/layout/editor update paths in this fixture, and TTFT differed (likely local EventSource timing/headless network-stack differences, not a rendering verdict).
- Bundle size is dominated by the static full Monaco import; lazy loading and tree-shaking are mandatory before judging release payload.
- Debug Tauri build and disabled compositing are not representative of release performance.

### Recommendation for the real build
- Keep the Tauri 2 + shared web UI direction viable; validate release build, memory/startup and OS-level input on real hardware in WP12/WP13.
- Carry both editors into a focused follow-up benchmark that isolates bundle size and lazy loading; choose between Monaco and CodeMirror using WP12 mockups and accessibility/keyboard review, not these timings alone.
- Treat the WebKitGTK 1.2–3.3× DOM overhead as a design constraint: keep lists virtualized, batch streaming DOM updates, and avoid large reactive re-renders.
