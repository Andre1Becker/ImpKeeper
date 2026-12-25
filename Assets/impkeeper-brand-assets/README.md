# ImpKeeper Brand Assets

Logo, Banner, Icons und Farben für **IMPKEEPER – AI Agent Orchestration**.

![ImpKeeper Banner](png/github-banner-1280x640.png)

## Inhalt

| Datei | Größe | Verwendung |
|---|---|---|
| `svg/impkeeper-emblem-neon.svg` | Vektor | Hauptlogo, dunkler Hintergrund |
| `svg/impkeeper-emblem-mono.svg` | Vektor | Einfarbig weiß, dunkler Hintergrund |
| `svg/impkeeper-wordmark.svg` | Vektor | Schriftzug mit Glow, dunkler Hintergrund |
| `svg/impkeeper-favicon.svg` | Vektor | Vereinfachtes Icon für kleine Größen |
| `png/github-banner-1280x640.png` | 1280x640 | README-Header, GitHub Social Preview |
| `png/social-card-1200x630.png` | 1200x630 | Open Graph, Link-Vorschau |
| `png/app-icon-512.png` | 512x512 | Launcher, Dock, transparente Ecken |
| `png/app-icon-256.png`, `png/app-icon-128.png` | 256x256, 128x128 | Kleinere Launcher-Größen |
| `png/favicon-32.png`, `png/favicon-16.png` | 32x32, 16x16 | Browser, System-Tray |
| `favicon.ico` | 16, 32, 48 | Browser-Fallback, Windows |
| `png/brand-sheet.png` | 1920x2440 | Übersicht aller Assets |

## Farben

| Name | Hex | RGB |
|---|---|---|
| Neon Pink | `#FF007F` | 255, 0, 127 |
| Cyber Magenta | `#E0218A` | 224, 33, 138 |
| Void Violet | `#9D00FF` | 157, 0, 255 |
| Dark Slate | `#0B0D12` | 11, 13, 18 |
| Pure White | `#FFFFFF` | 255, 255, 255 |

```css
:root {
  --neonPink: #FF007F;
  --cyberMagenta: #E0218A;
  --voidViolet: #9D00FF;
  --darkSlate: #0B0D12;
  --pureWhite: #FFFFFF;
}
```

## Typografie

- **Schriftzug:** IMPKEEPER Custom Display, Bold. Nur als SVG, keine Schriftdatei.
- **Code und Terminal:** [JetBrains Mono](https://www.jetbrains.com/lp/mono/)
- **Text und UI:** [Inter](https://rsms.me/inter/)

Schriftdateien sind nicht enthalten.

## Einbindung

Pfade gelten ab Repository-Root, wenn dieser Ordner dort als `impkeeper-brand-assets/` liegt.

### README-Header

```html
<p align="center">
  <img src="impkeeper-brand-assets/png/github-banner-1280x640.png" alt="ImpKeeper – AI Agent Orchestration & Runtime" width="100%">
</p>
```

### GitHub Social Preview

Repository → Settings → General → Social preview → `png/github-banner-1280x640.png` hochladen.

### Favicon und Open Graph

Pfade an den eigenen Webserver anpassen. `og:image` braucht eine absolute URL.

```html
<link rel="icon" href="/favicon.ico" sizes="any">
<link rel="icon" href="/impkeeper-favicon.svg" type="image/svg+xml">
<meta property="og:image" content="https://example.com/social-card-1200x630.png">
```

## Regeln

- Neon-Emblem, Mono-Emblem und Schriftzug nur auf dunklem Grund, ideal `#0B0D12`.
- Unter 48 px `impkeeper-favicon.svg` statt Neon-Emblem verwenden.
- Proportionen, Farben und Nasenring nicht verändern.
- Kein zusätzlicher Glow. Er ist in den SVGs enthalten.

## Lizenz

Für diese Assets ist noch keine Lizenz festgelegt. Das `MIT`-Badge in Banner und Sheet ist Teil des Designs. Vor Veröffentlichung klären, ob Logo und Name unter die Code-Lizenz fallen.
