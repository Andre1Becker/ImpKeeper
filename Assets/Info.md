# Brand assets

Graphic assets for ImpKeeper live in [`brand/`](brand/README.md): the complete brand kit with SVGs, PNG exports, Linux icon tree, favicons and GitHub headers, plus its generator sources (`brand/source/`).

Design direction, palette and usage rules are documented in [docs/brand.md](../docs/brand.md).

| Path | Contents |
|---|---|
| [`brand/symbol/`](brand/symbol/) | Symbol alone: standard, `-small`, glow, white, black; PNGs 64–1024 |
| [`brand/app-icon/`](brand/app-icon/) | Rounded-square app icon with glow, flat and small variants; PNGs 64–1024 |
| [`brand/linux/hicolor/`](brand/linux/hicolor/) | Freedesktop icon tree (16–512 px, scalable, symbolic) |
| [`brand/logo/`](brand/logo/) | Horizontal, stacked and wordmark-only logos for dark/light backgrounds; PNG @1x/@2x |
| [`brand/web/`](brand/web/) | `favicon.svg`, `favicon.ico`, `apple-touch-icon.png`, PWA icons 192/512 (mirrored in `ui/apps/web/public/brand/`) |
| [`brand/github/`](brand/github/) | `social-preview.png` (1280×640) and README heroes for dark/light themes (1280×400, @2x) |
| [`brand/source/`](brand/source/) | Generator sources: `build.py` (SVGs) and `render.mjs` (PNGs) |

The README header uses the theme-switching GitHub hero from `brand/github/`; the web UI serves its favicon and the Tauri desktop wrapper embeds the app icon from `brand/app-icon/`.

## Supplied replacement kit awaiting adoption (2026-12-25)

[`impkeeper-brand-assets/`](impkeeper-brand-assets/README.md) holds the owner-supplied replacement brand kit verbatim as received (neon imp emblem, uppercase wordmark, dark slate background, palette `#FF007F`/`#E0218A`/`#9D00FF`/`#0B0D12`; SVGs, PNG exports, favicon; German source README). It is **not yet active**: nothing in the product, README or docs references it. Planned adoption, open decisions (asset license, banner badges, light theme, derived variants) and slices are recorded in the [brand kit adoption brief](../docs/planned-slices/brand-assets-integration.md).
