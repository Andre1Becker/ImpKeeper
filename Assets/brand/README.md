# ImpKeeper brand kit

Neon imp emblem, uppercase `IMPKEEPER` wordmark, app icons, favicons and GitHub banners. Design rules and palette: [`docs/brand.md`](../../docs/brand.md). Licence: [`LICENSE.md`](LICENSE.md) (not Apache-2.0).

## Palette

Neon Pink `#FF007F` · Cyber Magenta `#E0218A` · Void Violet `#9D00FF` · Dark Slate `#0B0D12` · Pure White `#FFFFFF`
Derived for light surfaces: surface `#F7F8FB`, accent for `IMP` `#C2007A`, ink for `KEEPER` and the mono emblem `#0B0D12`.

## Folders

| Folder | Contents |
|---|---|
| `symbol/` | Emblem alone: neon, flat (no glow), mono (white), mono-dark (for light surfaces), small (16–32 px); PNGs 64–1024 |
| `app-icon/` | Rounded-square app icon: neon glow, flat, small variant; PNGs 64–1024 |
| `linux/hicolor/` | Freedesktop icon tree (16–512 px, `scalable`, `symbolic` for the tray) |
| `logo/` | Horizontal, stacked and wordmark-only; one variant for dark and one for light backgrounds; PNG @1x/@2x |
| `web/` | `favicon.svg`, `favicon.ico` (16/32/48), `favicon-16/32/48.png`, `apple-touch-icon.png`, `icon-192/512.png` |
| `github/` | `social-preview.png` (1280×640) and the README hero for dark and light themes (1280×400, @2x) |
| `source/` | Masters (`masters/`: the supplied SVGs verbatim) and the generator: `build.py` (SVGs, ICO), `render.mjs` (PNGs) |

The neon emblem and wordmark are for dark backgrounds only. Light backgrounds use the `-light-bg` logos and the mono emblem.

## Choosing a size

- 16–32 px: the `-small` (favicon) geometry.
- 48–64 px: `app-icon-flat` (no glow).
- 128 px and up: `app-icon` with glow.

## Installing on Linux

```sh
cp -r linux/hicolor/* ~/.local/share/icons/hicolor/
gtk-update-icon-cache ~/.local/share/icons/hicolor
```

In your `.desktop` file: `Icon=impkeeper`

## GitHub

Social preview: Settings → General → Social preview → upload `github/social-preview.png`.

README hero that switches with the GitHub theme:

```html
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="Assets/brand/github/readme-hero-dark.png">
  <img alt="ImpKeeper – an agent runtime and orchestrator" src="Assets/brand/github/readme-hero-light.png">
</picture>
```

## Regenerating

Copy `source/` into an empty folder, install the pinned render tooling and run the three steps:

```sh
npm init -y && npm i @fontsource/inter @resvg/resvg-js
uv run --with uharfbuzz --with fonttools --with brotli --with pillow python build.py
node render.mjs
uv run --with pillow python build.py ico
```

The output goes to `out/impkeeper-brand/` with the same layout as this folder. Copy it over `Assets/brand/` (keep `README.md`, `LICENSE.md` and `source/`), then mirror `web/` to `ui/apps/web/public/brand/` and `web/icon-512.png` to `ui/apps/desktop/src-tauri/icons/icon.png`.
