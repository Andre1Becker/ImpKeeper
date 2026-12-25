# Brand

The ImpKeeper identity is a dark, quiet developer-tool mark: an open circular signal ring with a terminal prompt (`>_`) inside.

## Palette

| Role | Value |
|---|---|
| Accent (dark backgrounds) | `#E4507A` |
| Accent (light backgrounds) | `#C7365F` |
| Background | `#0B0F17` |
| Text | `#E8ECF3` |

Wordmark: Unbounded SemiBold, outlined to paths in every SVG so the font does not need to be installed.

## Assets

All files live in [`Assets/brand/`](../Assets/brand/README.md), generated from `Assets/brand/source/build.py` (SVGs) and `Assets/brand/source/render.mjs` (PNGs):

- `symbol/` — the mark alone (standard, `-small` for 16–32 px, glow, white, black; PNG 64–1024).
- `app-icon/` — rounded-square icon with glow, flat (48–64 px) and small (16–32 px) variants; PNG 64–1024.
- `logo/` — horizontal, stacked and wordmark-only logos for dark and light backgrounds plus glow; SVG and PNG @1x/@2x.
- `linux/hicolor/` — Freedesktop icon tree for desktop installs (`Icon=impkeeper`).
- `web/` — favicons, `apple-touch-icon.png` and PWA icons; mirrored under `ui/apps/web/public/brand/`.
- `github/` — `social-preview.png` (1280×640) and the README hero for dark and light themes (1280×400, @2x).

## Where it is used

- [`README.md`](../README.md) — theme-switching hero (`<picture>` with `Assets/brand/github/readme-hero-{dark,light}.png`).
- `ui/apps/web/index.html` — favicon and PWA icons from `ui/apps/web/public/brand/`.
- `ui/packages/design-system/src/components/Shell.tsx` — inline symbol mark in the shell top bar.
- `ui/apps/desktop/src-tauri/icons/icon.png` — Tauri window/app icon.
- GitHub repository settings — upload `Assets/brand/github/social-preview.png` as the social preview.

## Choosing a size

- 16–32 px: use the `-small` variants; the prompt underscore is omitted and strokes are thicker.
- 48–64 px: use `app-icon-flat` (no glow).
- 128 px and up: use `app-icon` with glow.

## Planned replacement (not yet adopted)

An owner-supplied replacement kit (neon imp mark, palette `#FF007F`/`#E0218A`/`#9D00FF`/`#0B0D12`) is stored verbatim in [`Assets/impkeeper-brand-assets/`](../Assets/impkeeper-brand-assets/README.md); it is not yet referenced by the product, README or tests. Adoption is planned in the [brand kit adoption brief](planned-slices/brand-assets-integration.md) and keeps the tree above active until that slice is accepted.

## Changing the brand

Edit colours or text in `Assets/brand/source/build.py`, then run the build as described in [`Assets/brand/README.md`](../Assets/brand/README.md). Keep the mirrors (`ui/apps/web/public/brand/`, the Tauri icon and the inline symbol in `Shell.tsx`) in sync when the symbol changes.
