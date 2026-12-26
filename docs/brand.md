# Brand

The ImpKeeper identity is a neon imp: a horned imp head with a nose ring drawn in a pink-to-violet neon gradient, next to an uppercase IMPKEEPER wordmark. The neon emblem and wordmark are for dark backgrounds only; light surfaces use the derived variants below (ADR 0153).

## Palette

| Role | Value |
|---|---|
| Neon Pink (primary accent) | `#FF007F` |
| Cyber Magenta | `#E0218A` |
| Void Violet | `#9D00FF` |
| Dark Slate (dark background) | `#0B0D12` |
| Pure White (mono emblem and wordmark highlight) | `#FFFFFF` |
| Light surface (derived) | `#F7F8FB` |
| Light accent for `IMP` (derived) | `#C2007A` (5.53:1 on `#F7F8FB`) |
| Light ink for `KEEPER` and the mono emblem (derived) | `#0B0D12` (18.3:1 on `#F7F8FB`) |

Typography: the wordmark is outlined to paths (custom display, no font file); taglines and UI text use Inter; code and terminal text use JetBrains Mono.

Tagline (canonical): "an agent runtime and orchestrator. Tasks that outlive models, sessions and limits."

## Rules

- Neon emblem and wordmark only on dark backgrounds, ideally `#0B0D12`. No extra glow: the SVGs carry the glow filter.
- Do not alter the proportions, colours or the nose ring of the emblem, and never recolour the neon emblem.
- Below 48 px use the simplified favicon geometry (`symbol/impkeeper-symbol-small.svg`, `web/favicon.svg`).
- Light surfaces use the derived light variants (`*-light-bg`, the mono emblem in `#0B0D12`, `IMP` in `#C2007A`, `KEEPER` in `#0B0D12`), never the neon emblem on a light background.
- Banner layout: the emblem fills the height with 5–8 px free above and below its outline (the neon glow may run to the edge); the two tagline lines are centred under the wordmark. The banners carry no facts line.
- Social copy states only true facts. No badge, version or command that is not true. The supplied MIT-badged banner, social card and brand sheet are retired and must not be published.
- The product palette and the design tokens (`relay`, `ion`, `pulsar`, `phosphor`) are not the brand palette and stay unchanged by brand updates.

## Assets

All files live in [`Assets/brand/`](../Assets/brand/README.md). The owner-supplied SVGs are kept verbatim as masters in `Assets/brand/source/masters/`; `Assets/brand/source/build.py` writes the SVGs and `Assets/brand/source/render.mjs` the PNGs, and `build.py ico` the ICO:

- `symbol/` — the emblem alone: `impkeeper-symbol.svg` (neon), `-flat.svg` (crisp neon without glow), `-mono.svg` (white), `-mono-dark.svg` (dark, for light surfaces), `-small.svg` (favicon geometry); PNG 64–1024 for the neon and mono variants.
- `app-icon/` — rounded-square icons: `impkeeper-app-icon.svg` (neon glow), `-flat.svg`, `-small.svg`; PNG 64–1024.
- `linux/hicolor/` — Freedesktop icon tree for desktop installs (`Icon=impkeeper`), 16–512 px, `scalable`, `symbolic` for the tray.
- `logo/` — horizontal, stacked and wordmark-only logos for dark and light backgrounds; PNG @1x/@2x.
- `web/` — `favicon.svg`, `favicon.ico` (16/32/48), `favicon-16/32/48.png`, `apple-touch-icon.png`, `icon-192/512.png`; mirrored under `ui/apps/web/public/brand/`.
- `github/` — `social-preview.png` (1280×640) and the README hero for dark and light themes (1280×400, @2x).

## Where it is used

- [`README.md`](../README.md) — theme-switching hero (`<picture>` with `Assets/brand/github/readme-hero-{dark,light}.png`).
- `ui/apps/web/index.html` — favicon and apple-touch-icon from `ui/apps/web/public/brand/`.
- `ui/packages/design-system/src/components/Shell.tsx` — inline simplified mark in the shell top bar: `#FF007F` on dark panels (4.78:1 on `#111528`), `#C2007A` on light; colours in `components.css`.
- `ui/apps/desktop/src-tauri/icons/icon.png` — Tauri window/app icon (512 px app icon).
- GitHub repository settings — upload `Assets/brand/github/social-preview.png` as the social preview (manual owner action, tracked in [WP15](../docs/packages/WP15-integration-release.md)).

## Choosing a size

- 16–32 px: the `-small` (favicon) geometry.
- 48–64 px: `impkeeper-app-icon-flat` (no glow).
- 128 px and up: `impkeeper-app-icon` with glow.

## Changing the brand

Edit the masters in `Assets/brand/source/masters/` or the layout and text in `Assets/brand/source/build.py`, then run the build as described in [`Assets/brand/README.md`](../Assets/brand/README.md). Copy `out/impkeeper-brand/*` over `Assets/brand/` and keep the mirrors in sync (`ui/apps/web/public/brand/`, `ui/apps/desktop/src-tauri/icons/icon.png`). `ui/apps/web/tests/brand.test.ts` checks the mirror, sizes and references.

## Licence

The ImpKeeper name and the brand assets are not covered by Apache-2.0; see [`Assets/brand/LICENSE.md`](../Assets/brand/LICENSE.md).
