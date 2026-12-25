"""Builds the ImpKeeper brand kit as SVG sources (text outlined to paths)."""
import math
import os
import uharfbuzz as hb
from fontTools.ttLib import TTFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen

OUT = "out/impkeeper-brand"
ACCENT = "#E4507A"
ACCENT_ON_LIGHT = "#C7365F"
INK_DARK_BG = "#E8ECF3"
INK_LIGHT_BG = "#0B0F17"
BG = "#0B0F17"
MUTED = "#9AA3B5"
FONT_DIR = "node_modules/@fontsource"


def loadFont(woffPath, ttfPath):
    font = TTFont(woffPath)
    font.flavor = None
    font.save(ttfPath)
    blob = hb.Blob.from_file_path(ttfPath)
    return {"tt": TTFont(ttfPath), "hb": hb.Font(hb.Face(blob))}


os.makedirs("tmp", exist_ok=True)
UNBOUNDED = loadFont(f"{FONT_DIR}/unbounded/files/unbounded-latin-600-normal.woff2", "tmp/unbounded.ttf")
INTER = loadFont(f"{FONT_DIR}/inter/files/inter-latin-500-normal.woff2", "tmp/inter.ttf")


def shapeText(font, text, size, letterSpacingEm=0.0):
    """Returns list of (glyphName, x, cluster) in px plus total advance."""
    buf = hb.Buffer()
    buf.add_str(text)
    buf.guess_segment_properties()
    hb.shape(font["hb"], buf)
    upem = font["tt"]["head"].unitsPerEm
    scale = size / upem
    glyphOrder = font["tt"].getGlyphOrder()
    cursor = 0.0
    glyphs = []
    for info, pos in zip(buf.glyph_infos, buf.glyph_positions):
        glyphs.append((glyphOrder[info.codepoint], cursor + pos.x_offset * scale, info.cluster))
        cursor += pos.x_advance * scale + letterSpacingEm * size
    return glyphs, cursor - letterSpacingEm * size


def textPaths(font, segments, size, x, baseline, letterSpacingEm=0.0):
    """segments: list of (text, color). Returns (svg, width)."""
    fullText = "".join(t for t, _ in segments)
    glyphs, width = shapeText(font, fullText, size, letterSpacingEm)
    bounds = []
    acc = 0
    for text, color in segments:
        bounds.append((acc, acc + len(text), color))
        acc += len(text)
    glyphSet = font["tt"].getGlyphSet()
    scale = size / font["tt"]["head"].unitsPerEm
    byColor = {}
    for name, gx, cluster in glyphs:
        color = next(c for s, e, c in bounds if s <= cluster < e)
        pen = SVGPathPen(glyphSet)
        glyphSet[name].draw(TransformPen(pen, (scale, 0, 0, -scale, x + gx, baseline)))
        byColor.setdefault(color, []).append(pen.getCommands())
    svg = "".join(f'<path fill="{c}" d="{" ".join(d)}"/>' for c, d in byColor.items())
    return svg, width


def capHeight(font, size):
    return font["tt"]["OS/2"].sCapHeight * size / font["tt"]["head"].unitsPerEm


def wordmark(size, x, baseline, inkColor, accentColor):
    return textPaths(UNBOUNDED, [("Imp", accentColor), ("Keeper", inkColor)], size, x, baseline, -0.02)


def ringPoint(angleDeg, r, cx=100, cy=100):
    a = math.radians(angleDeg)
    return cx + r * math.cos(a), cy + r * math.sin(a)


def symbolBody(color, small=False):
    """Persistent loop symbol in a 200x200 box."""
    if small:
        r, stroke, gapHalf, tokenR = 62, 20, 27, 15
        x1, y1 = ringPoint(-90 + gapHalf, r)
        x2, y2 = ringPoint(-90 - gapHalf, r)
        return (
            f'<path d="M{x1:.1f} {y1:.1f} A{r} {r} 0 1 1 {x2:.1f} {y2:.1f}" fill="none" stroke="{color}" stroke-width="{stroke}" stroke-linecap="round"/>'
            f'<circle cx="100" cy="{100 - r}" r="{tokenR}" fill="{color}"/>'
            f'<path d="M80 80 L104 102 L80 124" fill="none" stroke="{color}" stroke-width="18" stroke-linecap="round" stroke-linejoin="round"/>'
        )
    r = 58
    x1, y1 = ringPoint(-70, r)
    x2, y2 = ringPoint(-110, r)
    return (
        f'<path d="M{x1:.1f} {y1:.1f} A{r} {r} 0 1 1 {x2:.1f} {y2:.1f}" fill="none" stroke="{color}" stroke-width="9" stroke-linecap="round"/>'
        f'<circle cx="100" cy="42" r="9" fill="{color}"/>'
        f'<path d="M84 86 L100 100 L84 114" fill="none" stroke="{color}" stroke-width="8" stroke-linecap="round" stroke-linejoin="round"/>'
        f'<line x1="106" y1="114" x2="120" y2="114" stroke="{color}" stroke-width="8" stroke-linecap="round"/>'
    )


def glowFilter(filterId, std):
    return (
        f'<filter id="{filterId}" x="-60%" y="-60%" width="220%" height="220%" color-interpolation-filters="sRGB">'
        f'<feGaussianBlur in="SourceGraphic" stdDeviation="{std * 0.3:.2f}" result="near"/>'
        f'<feComponentTransfer in="near" result="nearSoft"><feFuncA type="linear" slope="0.75"/></feComponentTransfer>'
        f'<feGaussianBlur in="SourceGraphic" stdDeviation="{std * 0.9:.2f}" result="far"/>'
        f'<feComponentTransfer in="far" result="farSoft"><feFuncA type="linear" slope="0.4"/></feComponentTransfer>'
        f'<feMerge><feMergeNode in="farSoft"/><feMergeNode in="nearSoft"/><feMergeNode in="SourceGraphic"/></feMerge>'
        f'</filter>'
    )


def placedSymbol(x, y, size, color=ACCENT, glow=False, small=False, filterId="glow"):
    scale = size / 200
    filterAttr = f' filter="url(#{filterId})"' if glow else ""
    return f'<g transform="translate({x:.2f} {y:.2f}) scale({scale:.4f})"{filterAttr}>{symbolBody(color, small)}</g>'


def svgDoc(width, height, body, defs="", title="ImpKeeper"):
    defsBlock = f"<defs>{defs}</defs>" if defs else ""
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" role="img">'
        f"<title>{title}</title>{defsBlock}{body}</svg>\n"
    )


def write(relPath, content):
    path = os.path.join(OUT, relPath)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(content)


def appIcon(size=1024, glow=True, small=False):
    radius = size * 0.225
    symbolSize = size * (0.78 if small else 0.66)
    offset = (size - symbolSize) / 2
    defs = glowFilter("glow", 10) if glow else ""
    body = (
        f'<rect width="{size}" height="{size}" rx="{radius}" fill="{BG}"/>'
        f'<rect x="1.5" y="1.5" width="{size - 3}" height="{size - 3}" rx="{radius - 1.5}" fill="none" stroke="#1F2633" stroke-width="3"/>'
        + placedSymbol(offset, offset, symbolSize, glow=glow, small=small)
    )
    return svgDoc(size, size, body, defs, "ImpKeeper app icon")


def horizontalLogo(inkColor, accentColor, glow=False):
    height = 200
    symbolSize = 200
    fontSize = 92
    cap = capHeight(UNBOUNDED, fontSize)
    baseline = height / 2 + cap / 2
    textX = symbolSize + 36
    text, textWidth = wordmark(fontSize, textX, baseline, inkColor, accentColor)
    width = math.ceil(textX + textWidth + 8)
    defs = glowFilter("glow", 10) if glow else ""
    return svgDoc(width, height, placedSymbol(0, 0, symbolSize, accentColor, glow) + text, defs)


def stackedLogo(inkColor, accentColor, glow=False):
    fontSize = 84
    _, textWidth = wordmark(fontSize, 0, 0, inkColor, accentColor)
    width = math.ceil(textWidth + 40)
    symbolSize = 260
    cap = capHeight(UNBOUNDED, fontSize)
    baseline = symbolSize + 40 + cap
    height = math.ceil(baseline + 24)
    text, _ = wordmark(fontSize, 20, baseline, inkColor, accentColor)
    defs = glowFilter("glow", 12) if glow else ""
    return svgDoc(width, height, placedSymbol((width - symbolSize) / 2, 0, symbolSize, accentColor, glow) + text, defs)


def wordmarkOnly(inkColor, accentColor):
    fontSize = 120
    cap = capHeight(UNBOUNDED, fontSize)
    text, textWidth = wordmark(fontSize, 4, cap + 4, inkColor, accentColor)
    descender = fontSize * 0.2  # room for the "p" descenders
    return svgDoc(math.ceil(textWidth + 8), math.ceil(cap + descender + 8), text)


def banner(width, height, symbolSize, fontSize, taglineLines, light=False):
    """taglineLines: list of (text, size, colorKey) with colorKey 'muted' or 'soft'."""
    bg, ink, accent = (("#F7F8FB", INK_LIGHT_BG, ACCENT_ON_LIGHT) if light else (BG, INK_DARK_BG, ACCENT))
    colors = {"muted": "#3D4554" if light else "#B4BCCB", "soft": "#5E6676" if light else "#7F889B"}
    _, textWidth = wordmark(fontSize, 0, 0, ink, accent)
    lineWidths = [shapeText(INTER, t, sz)[1] for t, sz, _ in taglineLines]
    gap = symbolSize * 0.18
    columnWidth = max([textWidth] + lineWidths)
    blockWidth = symbolSize + gap + columnWidth
    left = (width - blockWidth) / 2
    textX = left + symbolSize + gap
    cap = capHeight(UNBOUNDED, fontSize)
    # vertical metrics: wordmark cap, then each tagline line
    steps = []
    firstGap = fontSize * 0.5
    for i, (_, sz, _) in enumerate(taglineLines):
        steps.append((firstGap if i == 0 else sz * 1.05) + capHeight(INTER, sz))
    textBlock = cap + sum(steps)
    baseline = (height - textBlock) / 2 + cap
    text, _ = wordmark(fontSize, textX + (columnWidth - textWidth) / 2, baseline, ink, accent)
    lines = ""
    cursor = baseline
    for (t, sz, key), step, lineWidth in zip(taglineLines, steps, lineWidths):
        cursor += step
        svg, _ = textPaths(INTER, [(t, colors[key])], sz, textX + (columnWidth - lineWidth) / 2, cursor)
        lines += svg
    symbolY = (height - symbolSize) / 2
    body = (
        f'<rect width="{width}" height="{height}" fill="{bg}"/>'
        + placedSymbol(left, symbolY, symbolSize, accent, glow=not light)
        + text + lines
    )
    return svgDoc(width, height, body, glowFilter("glow", 10), "ImpKeeper – an agent runtime and orchestrator")


def main():
    line1 = "an agent runtime and orchestrator."
    line2 = "Tasks that outlive models, sessions and limits."

    # Master symbol
    write("symbol/impkeeper-symbol.svg", svgDoc(200, 200, symbolBody(ACCENT), title="ImpKeeper symbol"))
    write("symbol/impkeeper-symbol-small.svg", svgDoc(200, 200, symbolBody(ACCENT, small=True), title="ImpKeeper symbol (16-32 px)"))
    write("symbol/impkeeper-symbol-glow.svg", svgDoc(240, 240, placedSymbol(20, 20, 200, glow=True), glowFilter("glow", 10)))
    write("symbol/impkeeper-symbol-white.svg", svgDoc(200, 200, symbolBody("#FFFFFF")))
    write("symbol/impkeeper-symbol-black.svg", svgDoc(200, 200, symbolBody("#000000")))

    # App icons
    write("app-icon/impkeeper-app-icon.svg", appIcon(1024, glow=True))
    write("app-icon/impkeeper-app-icon-flat.svg", appIcon(1024, glow=False))
    write("app-icon/impkeeper-app-icon-small.svg", appIcon(1024, glow=False, small=True))
    write("linux/hicolor/scalable/apps/impkeeper.svg", appIcon(1024, glow=True))
    symbolic = '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 200 200">' + symbolBody("#2E3436", small=True) + "</svg>\n"
    write("linux/hicolor/symbolic/apps/impkeeper-symbolic.svg", symbolic)

    # In-app logos
    for theme, ink, accent in (("dark-bg", INK_DARK_BG, ACCENT), ("light-bg", INK_LIGHT_BG, ACCENT_ON_LIGHT)):
        write(f"logo/impkeeper-logo-horizontal-{theme}.svg", horizontalLogo(ink, accent))
        write(f"logo/impkeeper-logo-stacked-{theme}.svg", stackedLogo(ink, accent))
        write(f"logo/impkeeper-wordmark-{theme}.svg", wordmarkOnly(ink, accent))
    write("logo/impkeeper-logo-horizontal-dark-bg-glow.svg", horizontalLogo(INK_DARK_BG, ACCENT, glow=True))
    write("logo/impkeeper-logo-stacked-dark-bg-glow.svg", stackedLogo(INK_DARK_BG, ACCENT, glow=True))

    # GitHub
    socialLines = [(line1, 32, "muted"), (line2, 26, "soft")]
    heroLines = [(line1, 27, "muted"), (line2, 22, "soft")]
    write("github/social-preview.svg", banner(1280, 640, 270, 84, socialLines))
    write("github/readme-hero-dark.svg", banner(1280, 400, 200, 72, heroLines))
    write("github/readme-hero-light.svg", banner(1280, 400, 200, 72, heroLines, light=True))

    # Favicon source
    write("web/favicon.svg", svgDoc(200, 200, symbolBody(ACCENT, small=True), title="ImpKeeper"))


if __name__ == "__main__":
    main()
