"""Builds the ImpKeeper brand kit SVGs from the masters in source/masters/.

Usage: python3 build.py [ico]
  default: writes SVGs (and copies masters) into out/impkeeper-brand/
  ico:     wraps out/impkeeper-brand/web/favicon-{16,32,48}.png into web/favicon.ico
Requires: uharfbuzz, fonttools, pillow (ico), node_modules/@fontsource/inter for the banner text.
"""
import math
import os
import re
import sys

OUT = "out/impkeeper-brand"
HERE = os.path.dirname(os.path.abspath(__file__))
MASTERS = os.path.join(HERE, "masters")
FONT_DIR = "node_modules/@fontsource"

# Palette (docs/brand.md)
NEON_PINK = "#FF007F"
VIOLET = "#9D00FF"
DARK_SLATE = "#0B0D12"
WHITE = "#FFFFFF"
# Derived light-surface values
LIGHT_BG = "#F7F8FB"
LIGHT_ACCENT = "#C2007A"
LIGHT_INK = DARK_SLATE
LIGHT_MUTED = "#3D4554"
DARK_SOFT = "#C9CFDB"
DARK_MUTED = "#9AA3B5"

TAGLINE = "an agent runtime and orchestrator. Tasks that outlive models, sessions and limits."


def master(name):
    """Returns (viewBox, width, height, inner) of a master SVG."""
    t = open(os.path.join(MASTERS, name)).read()
    head = re.search(r"<svg[^>]*>", t).group(0)
    vb = re.search(r'viewBox="([^"]+)"', head).group(1)
    w = float(re.search(r'width="([\d.]+)"', head).group(1))
    h = float(re.search(r'height="([\d.]+)"', head).group(1))
    inner = t[t.index(">", t.index("<svg")) + 1 : t.rindex("</svg>")].strip()
    return vb, w, h, inner


def prefix_ids(inner, prefix):
    for i in ("mask", "ring", "wide", "tight", "outer", "inner", "nose", "keeper", "glow", "blur", "imp", "kee", "line"):
        inner = inner.replace(f'id="{i}"', f'id="{prefix}{i}"')
        inner = inner.replace(f'href="#{i}"', f'href="#{prefix}{i}"')
        inner = inner.replace(f"url(#{i})", f"url(#{prefix}{i})")
    return inner


def without_glow(inner):
    """Strip the two blurred neon glow groups, keeping the crisp strokes."""
    return re.sub(r'<g opacity="\.\d+" filter="url\(#[a-z]+(?:wide|tight)\)"[^>]*>.*?</g>', "", inner, flags=re.S)


def svg_doc(width, height, body, title="ImpKeeper"):
    w = math.ceil(width)
    h = math.ceil(height)
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" role="img">'
        f"<title>{title}</title>{body}</svg>\n"
    )


def emblem(variant="neon", prefix="e", height=None):
    """Returns (inner, viewBox, width, height) for the emblem variant, as a self-contained group."""
    caps = 'fill="none" stroke-linecap="round" stroke-linejoin="round"'
    if variant in ("neon", "flat"):
        vb, w, h, inner = master("emblem-neon.svg")
        inner = prefix_ids(inner if variant == "neon" else without_glow(inner), prefix)
        inner = f"<g {caps}>{inner}</g>"
    elif variant in ("mono", "mono-dark"):
        vb, w, h, inner = master("emblem-mono.svg")
        stroke = WHITE if variant == "mono" else LIGHT_INK
        inner = f'<g fill="none" stroke="{stroke}" stroke-width="15" stroke-linecap="round" stroke-linejoin="round">{inner}</g>'
    else:
        raise ValueError(variant)
    if height:
        w, h = w * height / h, height
    return inner, vb, w, h


def place_emblem(x, y, height, variant="neon", prefix="e"):
    inner, vb, w, h = emblem(variant, prefix, height)
    return f'<svg x="{x:.2f}" y="{y:.2f}" width="{w:.2f}" height="{h:.2f}" viewBox="{vb}">{inner}</svg>', w, h


def wordmark(kind="dark", prefix="w"):
    """Returns (inner, viewBox, width, height) at the master aspect ratio."""
    vb, w, h, inner = master("wordmark.svg")
    if kind == "dark":
        return prefix_ids(inner, prefix), vb, w, h
    # Light surfaces: no glow, dark KEEPER, derived light accent for IMP.
    inner = prefix_ids(inner, prefix)
    inner = re.sub(r'<g fill="url\(#' + prefix + r'glow\)"[^>]*>.*?</g>', "", inner, flags=re.S)
    inner = re.sub(r'<linearGradient id="' + prefix + r'keeper".*?</linearGradient>',
                   lambda m: m.group(0).split(">")[0] + f'><stop offset="0" stop-color="{LIGHT_INK}"/></linearGradient>', inner, flags=re.S)
    inner = inner.replace(f'fill="{NEON_PINK}"', f'fill="{LIGHT_ACCENT}"')
    return inner, vb, w, h


def place_wordmark(x, y, height, kind="dark", prefix="w"):
    inner, vb, w, h = wordmark(kind, prefix)
    w2 = w * height / h
    return f'<svg x="{x:.2f}" y="{y:.2f}" width="{w2:.2f}" height="{height:.2f}" viewBox="{vb}">{inner}</svg>', w2, height


# ---- text outlining (Inter) for taglines ---------------------------------------------
_FONTS = {}


def inter():
    if "inter" not in _FONTS:
        import uharfbuzz as hb
        from fontTools.ttLib import TTFont
        os.makedirs("tmp", exist_ok=True)
        font = TTFont(f"{FONT_DIR}/inter/files/inter-latin-500-normal.woff2")
        font.flavor = None
        font.save("tmp/inter.ttf")
        _FONTS["inter"] = {"tt": TTFont("tmp/inter.ttf"), "hb": hb.Font(hb.Face(hb.Blob.from_file_path("tmp/inter.ttf")))}
    return _FONTS["inter"]


def shape(font, text, size, letterSpacingEm=0.0):
    import uharfbuzz as hb
    buf = hb.Buffer()
    buf.add_str(text)
    buf.guess_segment_properties()
    hb.shape(font["hb"], buf)
    upem = font["tt"]["head"].unitsPerEm
    scale = size / upem
    order = font["tt"].getGlyphOrder()
    cursor, glyphs = 0.0, []
    for info, pos in zip(buf.glyph_infos, buf.glyph_positions):
        glyphs.append((order[info.codepoint], cursor + pos.x_offset * scale))
        cursor += pos.x_advance * scale + letterSpacingEm * size
    return glyphs, cursor - letterSpacingEm * size


def text_path(text, size, x, baseline, color, letterSpacingEm=0.0):
    from fontTools.pens.svgPathPen import SVGPathPen
    from fontTools.pens.transformPen import TransformPen
    font = inter()
    glyphs, width = shape(font, text, size, letterSpacingEm)
    gs = font["tt"].getGlyphSet()
    scale = size / font["tt"]["head"].unitsPerEm
    cmds = []
    for name, gx in glyphs:
        pen = SVGPathPen(gs)
        gs[name].draw(TransformPen(pen, (scale, 0, 0, -scale, x + gx, baseline)))
        cmds.append(pen.getCommands())
    return f'<path fill="{color}" d="{" ".join(cmds)}"/>', width


def cap_height(size):
    f = inter()
    return f["tt"]["OS/2"].sCapHeight * size / f["tt"]["head"].unitsPerEm


# ---- assets ---------------------------------------------------------------------------

def write(rel, content):
    path = os.path.join(OUT, rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(content)


def app_icon(variant="glow", size=1024):
    """Rounded-square app icon. glow = neon emblem, flat = crisp neon without glow, small = favicon geometry."""
    if variant == "small":
        _, _, _, inner = master("favicon.svg")
        return svg_doc(size, size, f'<svg viewBox="0 0 32 32" width="{size}" height="{size}"><g fill="none">{inner}</g></svg>',
                       "ImpKeeper app icon (small)")
    # place emblem centred by height of its viewBox (800x940)
    eh = size * 0.68
    ew = eh * 800 / 940
    e, _, _ = place_emblem((size - ew) / 2, (size - eh) / 2, eh, "neon" if variant == "glow" else "flat", "a")
    r = size * 0.225
    frame = (f'<rect width="{size}" height="{size}" rx="{r:.1f}" fill="{DARK_SLATE}"/>'
             f'<rect x="{size * 0.030:.1f}" y="{size * 0.030:.1f}" width="{size * 0.94:.1f}" height="{size * 0.94:.1f}" '
             f'rx="{r * 0.875:.1f}" fill="none" stroke="{NEON_PINK}" stroke-width="{size * 0.012:.1f}"/>')
    return svg_doc(size, size, frame + e, "ImpKeeper app icon")


def horizontal_logo(kind="dark"):
    eh = 260.0
    wh = 118.0
    pad = 36.0
    gap = 46.0
    variant = "neon" if kind == "dark" else "mono-dark"
    _, ew, _ = place_emblem(pad, 0, eh, variant, "e")
    _, ww, _ = place_wordmark(pad + ew + gap, 0, wh, kind, "w")
    h = eh
    e, _, _ = place_emblem(pad, 0, eh, variant, "e")
    w, _, _ = place_wordmark(pad + ew + gap, (h - wh) / 2, wh, kind, "w")
    return svg_doc(pad + ew + gap + ww + pad, h, e + w, "ImpKeeper logo")


def stacked_logo(kind="dark"):
    eh = 230.0
    wh = 96.0
    variant = "neon" if kind == "dark" else "mono-dark"
    _, ew, _ = place_emblem(0, 0, eh, variant, "e")
    _, ww, _ = place_wordmark(0, 0, wh, kind, "w")
    width = max(ew, ww) + 80
    gap = 34.0
    e, ew, _ = place_emblem((width - ew) / 2, 20, eh, variant, "e")
    w, ww, _ = place_wordmark((width - ww) / 2, 20 + eh + gap, wh, kind, "w")
    return svg_doc(width, 20 + eh + gap + wh + 30, e + w, "ImpKeeper stacked logo")


def wordmark_only(kind="dark"):
    inner, vb, w, h = wordmark(kind, "w")
    return svg_doc(w, h, inner, "ImpKeeper wordmark")


# Crisp ink bounds (x0, y0, x1, y1) in master units, without the neon glow.
EMBLEM_INK = (114.5, 99.5, 773.5, 904.5)
WORDMARK_INK = (208.0, 216.0, 2267.0, 513.0)


def banner(width, height, light=False, side=24.0, gap=36.0, edge=8.0):
    """Emblem at full height (edge px free above and below), text column centred beside it.

    gap is measured from the horn tip; it may be negative because the head is narrower than the horns.
    """
    kind = "light" if light else "dark"
    color = LIGHT_MUTED if light else DARK_SOFT
    line1, line2 = TAGLINE.split(". ")
    line1 += "."

    ex0, ey0, ex1, ey1 = EMBLEM_INK
    es = (height - 2 * edge) / (ey1 - ey0)
    variant = "mono-dark" if light else "neon"
    evx, evy, _, evh = map(float, emblem(variant, "e")[1].split())
    e, _, _ = place_emblem(side - (ex0 - evx) * es, edge - (ey0 - evy) * es, evh * es, variant, "e")

    wx0, wy0, wx1, wy1 = WORDMARK_INK
    left = side + (ex1 - ex0) * es + gap
    col = width - side - left
    ws = col / (wx1 - wx0)
    wvx, wvy, _, wvh = map(float, wordmark(kind, "w")[1].split())

    # The second line spans the wordmark; the first keeps its 5:4 size ratio.
    fs2 = col / text_path(line2, 1, 0, 0, color)[1]
    fs1 = fs2 * 1.25
    wm_h = (wy1 - wy0) * ws
    lead1, lead2 = fs1 * 0.75, fs1 * 0.62
    block = wm_h + lead1 + cap_height(fs1) + lead2 + cap_height(fs2)
    top = (height - block) / 2
    w, _, _ = place_wordmark(left - (wx0 - wvx) * ws, top - (wy0 - wvy) * ws, wvh * ws, kind, "w")
    y1 = top + wm_h + lead1 + cap_height(fs1)
    y2 = y1 + lead2 + cap_height(fs2)

    def centred(text, size, baseline):
        text_w = text_path(text, size, 0, 0, color)[1]
        return text_path(text, size, left + (col - text_w) / 2, baseline, color)[0]

    bg = LIGHT_BG if light else DARK_SLATE
    body = f'<rect width="{width}" height="{height}" fill="{bg}"/>' + e + w + centred(line1, fs1, y1) + centred(line2, fs2, y2)
    return svg_doc(width, height, body, "ImpKeeper – " + TAGLINE)


def main():
    hb = master("emblem-neon.svg")
    sym = master("emblem-mono.svg")
    fav = master("favicon.svg")

    # Symbols
    for name, variant in (("symbol", "neon"), ("symbol-flat", "flat"), ("symbol-mono", "mono"), ("symbol-mono-dark", "mono-dark")):
        inner, vb, w, h = emblem(variant, "s")
        write(f"symbol/impkeeper-{name}.svg", svg_doc(w, h, inner, f"ImpKeeper symbol ({variant})"))
    write("symbol/impkeeper-symbol-small.svg", svg_doc(float(fav[1]), float(fav[2]), f'<g fill="none">{fav[3]}</g>', "ImpKeeper symbol (small, 16-32 px)"))

    # App icons
    write("app-icon/impkeeper-app-icon.svg", app_icon("glow"))
    write("app-icon/impkeeper-app-icon-flat.svg", app_icon("flat"))
    write("app-icon/impkeeper-app-icon-small.svg", app_icon("small"))
    write("linux/hicolor/scalable/apps/impkeeper.svg", app_icon("glow"))
    write("linux/hicolor/symbolic/apps/impkeeper-symbolic.svg",
          '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 32 32"><g fill="none">'
          + fav[3].replace("url(#line)", "#2E3436").replace('stroke="#FFFFFF"', 'stroke="#2E3436"')
          + "</g></svg>\n")

    # Logos
    for kind, name in (("dark", "dark-bg"), ("light", "light-bg")):
        write(f"logo/impkeeper-logo-horizontal-{name}.svg", horizontal_logo(kind))
        write(f"logo/impkeeper-logo-stacked-{name}.svg", stacked_logo(kind))
        write(f"logo/impkeeper-wordmark-{name}.svg", wordmark_only(kind))

    # Web
    write("web/favicon.svg", open(os.path.join(MASTERS, "favicon.svg")).read())

    # GitHub
    write("github/readme-hero-dark.svg", banner(1280, 400, light=False))
    write("github/readme-hero-light.svg", banner(1280, 400, light=True))
    write("github/social-preview.svg", banner(1280, 640, gap=-50.0))


def ico():
    from PIL import Image
    base = os.path.join(OUT, "web")
    imgs = [Image.open(os.path.join(base, f"favicon-{s}.png")).convert("RGBA") for s in (16, 32, 48)]
    imgs[-1].save(os.path.join(base, "favicon.ico"), format="ICO", sizes=[(16, 16), (32, 32), (48, 48)], append_images=imgs[:-1])
    print("wrote", os.path.join(base, "favicon.ico"))


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "ico":
        ico()
    else:
        main()
