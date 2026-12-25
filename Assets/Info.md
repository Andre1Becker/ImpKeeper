# Brand assets

Graphic assets for ImpKeeper live in [`brand/`](brand/README.md): the neon imp brand kit with SVGs, PNG exports, Linux icon tree, favicons and GitHub banners, plus its masters and generator sources (`brand/source/`).

Design direction, palette and usage rules are documented in [docs/brand.md](../docs/brand.md). The ImpKeeper name and these assets are not under Apache-2.0; see [brand/LICENSE.md](brand/LICENSE.md).

| Path | Contents |
|---|---|
| [`brand/symbol/`](brand/symbol/) | Emblem alone: neon, flat, mono, mono-dark, small; PNGs 64–1024 |
| [`brand/app-icon/`](brand/app-icon/) | Rounded-square app icon: neon glow, flat and small variants; PNGs 64–1024 |
| [`brand/linux/hicolor/`](brand/linux/hicolor/) | Freedesktop icon tree (16–512 px, scalable, symbolic) |
| [`brand/logo/`](brand/logo/) | Horizontal, stacked and wordmark-only logos for dark/light backgrounds; PNG @1x/@2x |
| [`brand/web/`](brand/web/) | `favicon.svg`, `favicon.ico`, `apple-touch-icon.png`, PWA icons 192/512 (mirrored in `ui/apps/web/public/brand/`) |
| [`brand/github/`](brand/github/) | `social-preview.png` (1280×640) and README heroes for dark/light themes (1280×400, @2x) |
| [`brand/source/`](brand/source/) | Supplied SVG masters (`masters/`) and the generator: `build.py` (SVGs, ICO) and `render.mjs` (PNGs) |

The README header uses the theme-switching GitHub hero from `brand/github/`; the web UI serves its favicon and PWA icons from `brand/web/` (mirrored in `ui/apps/web/public/brand/`), and the Tauri desktop wrapper embeds the 512 px app icon.
