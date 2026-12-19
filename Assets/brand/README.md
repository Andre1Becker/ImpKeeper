# SynapBench Brand Kit

Accent `#E4507A` (on light backgrounds `#C7365F`) · Background `#0B0F17` · Text `#E8ECF3`
Wordmark: Unbounded SemiBold (600), outlined to paths. The font does not need to be installed.

## Folders

| Folder | Contents |
|---|---|
| `symbol/` | Symbol alone: standard, `-small` (thicker strokes for 16–32 px), glow, white, black; PNGs 64–1024 |
| `app-icon/` | App icon (rounded square, dark): with glow, flat, small variant; PNGs 64–1024 |
| `linux/hicolor/` | Ready-made Freedesktop icon tree (16–512 px, `scalable`, `symbolic` for the tray) |
| `logo/` | Horizontal, stacked and wordmark-only; one variant each for dark and light backgrounds, plus glow; PNG @1x/@2x |
| `web/` | `favicon.svg`, `favicon.ico` (16/32/48), `apple-touch-icon.png`, `icon-192/512.png` |
| `github/` | `social-preview.png` (1280×640) and README hero for dark and light themes (1280×400, @2x) |

## Choosing a size

- 16–32 px: use the `-small` variants. The prompt underscore is left out and the strokes are thicker.
- 48–64 px: use `app-icon-flat` (no glow).
- 128 px and up: use `app-icon` with glow.

## Installing on Linux

```sh
cp -r linux/hicolor/* ~/.local/share/icons/hicolor/
gtk-update-icon-cache ~/.local/share/icons/hicolor
```

In your `.desktop` file: `Icon=synapbench`

## GitHub

Social preview: Settings → General → Social preview → upload `github/social-preview.png`.

README hero that switches with the GitHub theme:

```html
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="Assets/brand/github/readme-hero-dark.png">
  <img alt="SynapBench – an agent runtime and orchestrator" src="Assets/brand/github/readme-hero-light.png">
</picture>
```

## Regenerating

`source/build.py` writes the SVGs and `source/render.mjs` writes the PNGs. Copy both into an empty folder, change colors or text in `build.py`, then run:

```sh
npm init -y && npm i @fontsource/unbounded @fontsource/inter @resvg/resvg-js
pip install fonttools brotli uharfbuzz pillow
python3 build.py && node render.mjs
```

The output goes to `out/synapbench-brand/`. `favicon.ico` is built separately from `web/favicon-{16,32,48}.png` with Pillow.
