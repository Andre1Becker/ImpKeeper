# Brand asset prompts

Image-generation prompts for the SynapBench icon and GitHub hero banner, written for Google Nano Banana (Gemini Image). Generate the icon first; it defines the mark, which the banner then reuses as a reference image.

## Design direction

- Dark, quiet developer-tool look consistent with the UI brief: near-black `#0B0D12`, warm white `#F2F4F8`, muted gray `#9AA4B2`, restrained teal accent `#2DD4BF` (dark teal `#0D9488` on light backgrounds).
- Mark: a bold geometric `S` drawn as one continuous rounded signal path with two terminal nodes and one central hub node, evoking synapse and orchestration. It must stay readable at 16 px and survive circular/rounded masking.

## 1. App icon / favicon

Generate at 1024x1024. Feeds `favicon.ico` (16/32/48), apple-touch-icon (180x180), PWA icons (192/512) and a maskable variant (80% safe zone).

```text
Create a square app icon (1024x1024) for "SynapBench", an independent Linux-native AI agent runtime and orchestrator.

CONCEPT — the mark is a single bold geometric letter "S" drawn as a signal path:
- The "S" is built from one continuous, thick rounded stroke (like a circuit trace or axon) with two small solid circular terminals: one at the top-right start, one at the bottom-left end.
- The middle of the "S" passes through one slightly larger node dot, suggesting a synapse / orchestrator hub relaying a signal.
- Shape is symmetrical, compact, centered, and readable as an "S" at 16x16 pixels. No thin lines, no small details, no gradients inside the mark.

STYLE:
- Flat, minimal, modern developer-tool aesthetic; soft geometric forms; crisp edges.
- Deep near-black charcoal background (#0B0D12).
- Mark in warm white (#F2F4F8) with one accent color: a restrained electric teal (#2DD4BF) used only for the node dots and a subtle glow.
- Very subtle radial glow behind the mark; optional faint 1px grid texture at very low opacity.

COMPOSITION:
- The mark occupies about 62% of the canvas, perfectly centered, inside a generous empty margin (at least 18% on every side) so the icon survives circular and rounded-square masking.
- Solid background reaching all edges; no outer rounded-corner frame drawn in, no drop shadow outside the canvas.

OUTPUT: 1024x1024, sharp, high contrast, designed to be scaled down.

DO NOT: include any text or letters other than the "S" mark, multiple logo variants, 3D rendering, chrome or glass effects, photorealism, people, robots, brains, sci-fi noise, purple/pink AI gradients, watermarks, extra symbols, or a busy background.
```

Light variant: same prompt with background `#F7F8FA`, mark `#0B0D12`, accent `#0D9488`.

## 2. GitHub hero banner

GitHub recommends 1280x640 (2:1) for the repository social preview; the same image works as a README header. Nano Banana does not offer 2:1 directly: generate 16:9 at 2K/4K and crop centrally to 2:1. Attach the generated icon as a reference image.

```text
Create a wide hero banner for the GitHub repository of "SynapBench", an independent Linux-native AI agent runtime and orchestrator.

Use the attached icon as the logo mark: reproduce its "S" signal-path mark and colors exactly, do not redesign it.

LAYOUT (wide 16:9 image, design vertically centered with generous top/bottom safe margins so it can be cropped to 2:1):
- Left half: the enlarged SynapBench mark, followed by the wordmark "SynapBench" in a clean geometric sans-serif (Inter-like), semibold, warm white (#F2F4F8). Underneath, one short tagline in smaller regular weight, muted gray (#9AA4B2):
  "Agent runtime & orchestrator"
  and below it, smaller monospace line (JetBrains Mono-like), teal accent (#2DD4BF):
  "Tasks that outlive models, sessions and limits."
- Right half: an abstract, quiet node-graph illustration — a sparse network of thin lines connecting a few circular nodes, with one central hub node slightly glowing in teal, hinting at orchestration and signal routing. Faint and low-contrast, receding into the background; it must not compete with the text.

TEXT RULES: render only the exact text given above, spelled exactly:
"SynapBench"
"Agent runtime & orchestrator"
"Tasks that outlive models, sessions and limits."
No other words, badges, version numbers, or logos.

STYLE:
- Deep near-black charcoal background (#0B0D12) with a subtle vertical gradient and very faint grid or dotted texture.
- Flat, minimal, technical, developer-tool look; calm and premium; crisp typography; plenty of negative space.
- Accent color teal (#2DD4BF) used sparingly.

DO NOT: clutter, 3D renders, glossy or glass effects, robots, humanoid faces, brains, neon cyberpunk, purple/pink gradients, stock-photo elements, extra text, misspellings, watermarks, busy backgrounds, or text touching the image edges.
```

## Export checklist

- Icon: derive `favicon.ico` (16/32/48), apple-touch-icon 180x180, PWA 192x192 and 512x512 (plus a maskable variant with 80% safe zone) from the 1024x1024 master.
- Banner: generate at 2752x1536 (16:9), crop centrally to 2:1, downscale to 1280x640.
- Verify the icon at 16 px and 32 px, and check banner spelling. Fix text errors with a targeted edit/inpaint instead of regenerating.
